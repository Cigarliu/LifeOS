//! A local byte pipe, addressed by Windows login session and user SID.
//! The client verifies the peer before sending a capability. No TCP listener.
use super::*;
use std::{
    fs::{File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    sync::Semaphore,
};
use tokio_util::sync::CancellationToken;
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Security::{Authorization::*, Cryptography::*, *},
        System::{
            Pipes::GetNamedPipeServerProcessId, RemoteDesktop::ProcessIdToSessionId, Threading::*,
        },
    },
};

const BROKEN: &str = "无法建立安全的 LifeOS 本机连接。";

pub(super) fn random() -> Res<String> {
    let mut b = [0u8; 32];
    unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok() }
        .map_err(|_| BROKEN)?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}
fn user(pid: u32) -> Res<(String, u32)> {
    unsafe {
        let mut session = 0;
        ProcessIdToSessionId(pid, &mut session).map_err(|_| BROKEN)?;
        let proc =
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(|_| BROKEN)?;
        let mut token = HANDLE::default();
        let ok = OpenProcessToken(proc, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(proc);
        ok.map_err(|_| BROKEN)?;
        let mut data = [0usize; 128];
        let mut count = 0;
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(data.as_mut_ptr().cast()),
            std::mem::size_of_val(&data) as u32,
            &mut count,
        );
        let _ = CloseHandle(token);
        ok.map_err(|_| BROKEN)?;
        let sid = (*data.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut s = PWSTR::null();
        ConvertSidToStringSidW(sid, &mut s).map_err(|_| BROKEN)?;
        let owned = s.to_string();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        Ok((owned.map_err(|_| BROKEN)?, session))
    }
}
fn current() -> Res<(String, u32)> {
    user(unsafe { GetCurrentProcessId() })
}
fn name(login: &(String, u32)) -> String {
    format!(r"\\.\pipe\LifeOS.MCP.1.{}.{}", login.1, login.0)
}

fn create(login: &(String, u32), first: bool) -> Res<NamedPipeServer> {
    let acl: Vec<_> = format!("D:P(A;;GA;;;{})\0", login.0)
        .encode_utf16()
        .collect();
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(acl.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .map_err(|_| BROKEN)?;
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let result = ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .in_buffer_size(8192)
            .out_buffer_size(16384)
            .create_with_security_attributes_raw(name(login), std::ptr::addr_of_mut!(attrs).cast());
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        result.map_err(|_| BROKEN.into())
    }
}
pub(super) struct Listener {
    stop: CancellationToken,
    join: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}
impl Listener {
    pub fn start() -> Res<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| BROKEN)?;
        let who = current()?;
        let first = {
            let _entry = runtime.enter();
            create(&who, true)?
        };
        let stop = CancellationToken::new();
        let wake = stop.clone();
        let join=std::thread::Builder::new().name("lifeos-mcp".into()).spawn(move||{
            runtime.block_on(async move {
                let mut pipe=first;
                let slots=Arc::new(Semaphore::new(12));
                loop {
                    tokio::select!{
                        _=wake.cancelled()=>break,
                        result=pipe.connect()=>{
                            let Ok(next)=create(&who,false) else{break};
                            let connected=std::mem::replace(&mut pipe,next);
                            if result.is_ok(){
                                if let Ok(slot)=slots.clone().try_acquire_owned(){
                                    tokio::spawn(async move {let _slot=slot;let _=connection(connected).await;});
                                }
                            }
                        }
                    }
                }
            });
            runtime.shutdown_background();
        }).map_err(|_|BROKEN)?;
        Ok(Self {
            stop,
            join: Some(join),
        })
    }
    pub fn live(&self) -> bool {
        self.join.as_ref().is_some_and(|j| !j.is_finished())
    }
}
async fn connection(mut pipe: NamedPipeServer) -> Option<()> {
    let mut session = host::Session::new().ok()?;
    let _guard = session.cancellation().drop_guard();
    loop {
        let n = pipe.read_u32_le().await.ok()? as usize;
        if n == 0 || n > LIMIT + 512 {
            return None;
        }
        let mut bytes = vec![0; n];
        pipe.read_exact(&mut bytes).await.ok()?;
        let request: Value = serde_json::from_slice(&bytes).ok()?;
        let mut task = tokio::task::spawn_blocking(move || {
            let ticket = host::epoch();
            let bytes = match session.run(&request, ticket) {
                Ok(bytes) => Some(bytes),
                Err(e) => serde_json::to_vec(&error(&e)).ok(),
            };
            (session, ticket, bytes)
        });
        // EOF before approval cancels this connection. Never send data to a
        // replacement process or execute further commands on a closed session.
        let (next, ticket, bytes) = tokio::select! {
            v=&mut task=>v.ok()?,
            _=pipe.read_u8()=>return None,
        };
        session = next;
        let mut bytes = bytes?;
        if bytes.len() > MAX_OUT || ticket != host::epoch() {
            bytes = serde_json::to_vec(&error(DENIED)).ok()?
        }
        pipe.write_u32_le(bytes.len() as u32).await.ok()?;
        for chunk in bytes.chunks(8192) {
            if ticket != host::epoch() {
                return None;
            }
            tokio::time::timeout(Duration::from_secs(5), pipe.write_all(chunk))
                .await
                .ok()?
                .ok()?;
        }
    }
}

pub(super) struct Bridge {
    login: (String, u32),
    file: Option<File>,
    client: String,
    grant: String,
}
impl Bridge {
    pub fn new(client: &str, grant: &str) -> Res<Self> {
        Ok(Self {
            login: current()?,
            file: None,
            client: client.to_string(),
            grant: grant.to_string(),
        })
    }
    fn connect(&self) -> Res<File> {
        let path = name(&self.login);
        for _ in 0..16 {
            // SECURITY_IDENTIFICATION prevents the server impersonating a caller.
            match OpenOptions::new()
                .read(true)
                .write(true)
                .security_qos_flags(0x10000)
                .open(&path)
            {
                Ok(f) => {
                    let mut pid = 0;
                    unsafe { GetNamedPipeServerProcessId(HANDLE(f.as_raw_handle()), &mut pid) }
                        .map_err(|_| BROKEN)?;
                    if user(pid)? != self.login {
                        return Err(BROKEN.into());
                    }
                    return Ok(f);
                }
                Err(e) if e.raw_os_error() == Some(231) => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(_) => break,
            }
        }
        Err(OFFLINE.into())
    }
    pub fn call(&mut self, name: &str, args: &Value) -> Res<Value> {
        let mut f = match self.file.take() {
            Some(f) => f,
            None => self.connect()?,
        };
        let msg = serde_json::to_vec(
            &json!({"client":self.client,"grant":self.grant,"name":name,"args":args}),
        )
        .map_err(|_| BROKEN)?;
        if msg.len() > LIMIT + 512 {
            return Err(TOO_LARGE.into());
        }
        f.write_all(&(msg.len() as u32).to_le_bytes())
            .and_then(|_| f.write_all(&msg))
            .map_err(|_| OFFLINE)?;
        let mut n = [0; 4];
        f.read_exact(&mut n).map_err(|_| OFFLINE)?;
        let size = u32::from_le_bytes(n) as usize;
        if size > MAX_OUT {
            return Err(BROKEN.into());
        }
        let mut bytes = vec![0; size];
        f.read_exact(&mut bytes).map_err(|_| OFFLINE)?;
        let result = serde_json::from_slice(&bytes).map_err(|_| BROKEN)?;
        self.file = Some(f);
        Ok(result)
    }
}

// An idle bridge can keep the image mapped even after the tray exits. Keep
// this event alive for the bridge lifetime; setup can signal all local bridges.
fn upgrade_event() -> Res<HANDLE> {
    unsafe {
        CreateEventW(
            None,
            true,
            false,
            windows::core::w!("Local\\LifeOS.MCP.Upgrade.1"),
        )
    }
    .map_err(|_| BROKEN.into())
}
pub(super) fn bridge_lifetime() -> Res<()> {
    let h = upgrade_event()?;
    if unsafe { WaitForSingleObject(h, 0) } != WAIT_TIMEOUT {
        unsafe {
            let _ = CloseHandle(h);
        }
        return Err(BROKEN.into());
    }
    let handle = h.0 as usize;
    std::thread::Builder::new()
        .name("lifeos-setup".into())
        .stack_size(64 * 1024)
        .spawn(move || unsafe {
            let h = HANDLE(handle as _);
            if WaitForSingleObject(h, INFINITE) == WAIT_OBJECT_0 {
                std::process::exit(0);
            }
            let _ = CloseHandle(h);
        })
        .map_err(|_| BROKEN)?;
    Ok(())
}
pub(crate) struct Handoff(usize);
pub(crate) fn handoff() -> Res<Handoff> {
    let h = upgrade_event()?;
    let guard = Handoff(h.0 as usize);
    unsafe { SetEvent(h) }.map_err(|_| BROKEN)?;
    Ok(guard)
}
impl Drop for Handoff {
    fn drop(&mut self) {
        let h = HANDLE(self.0 as _);
        unsafe {
            let _ = ResetEvent(h);
            let _ = CloseHandle(h);
        }
    }
}
