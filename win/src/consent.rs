//! Only the documented WGC capability is requested, once on the UI STA.
//! A later session can check revocation without displaying another prompt.
use windows::{
    core::{h, Error, Result},
    Foundation::Metadata::ApiInformation,
    Graphics::Capture::{GraphicsCaptureAccess, GraphicsCaptureAccessKind},
    Security::Authorization::AppCapabilityAccess::{AppCapability, AppCapabilityAccessStatus},
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, E_ABORT, E_FAIL},
        Storage::Packaging::Appx::GetCurrentPackageFullName,
    },
};
use windows_future::{AsyncOperationCompletedHandler, AsyncStatus};

type Complete = unsafe extern "C" fn(u32, i32);

/// # Safety
/// This ABI entry point takes no caller-owned resources.
#[no_mangle]
pub unsafe extern "C" fn has_identity() -> i32 {
    (GetCurrentPackageFullName(&mut 0, None) == ERROR_INSUFFICIENT_BUFFER) as i32
}

// A null WinRT reference maps to an empty windows-rs error (HRESULT 0).
// Never forward this as an access decision.
fn failure(error: Error) -> i32 {
    let hr = error.code();
    if hr.is_err() {
        hr.0
    } else {
        E_FAIL.0
    }
}

unsafe fn request_access(request: u32, complete: Complete) -> Result<()> {
    if !ApiInformation::IsPropertyPresent(
        h!("Windows.Graphics.Capture.GraphicsCaptureSession"),
        h!("IsBorderRequired"),
    )? || !ApiInformation::IsMethodPresent(
        h!("Windows.Graphics.Capture.GraphicsCaptureAccess"),
        h!("RequestAccessAsync"),
    )? {
        complete(request, -2);
        return Ok(());
    }
    let grant = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)?;
    grant.SetCompleted(
        &AsyncOperationCompletedHandler::<AppCapabilityAccessStatus>::new(move |op, status| {
            let result = op.ok().and_then(|op| {
                if status == AsyncStatus::Completed {
                    op.GetResults().map(|access| access.0)
                } else {
                    op.ErrorCode()
                        .map(|hr| if hr.is_err() { hr.0 } else { E_ABORT.0 })
                }
            });
            complete(request, result.unwrap_or_else(failure));
            Ok(())
        }),
    )
}

/// # Safety
/// Call on the Win32 STA. The callback must remain valid for asynchronous
/// completion, accept calls from WinRT and never unwind across the ABI.
#[no_mangle]
pub unsafe extern "C" fn border_dialog(request: u32, complete: Complete) {
    if let Err(error) = request_access(request, complete) {
        complete(request, failure(error));
    }
}

/// # Safety
/// Call from a thread initialized for WinRT.
#[no_mangle]
pub unsafe extern "C" fn check_border_access() -> i32 {
    AppCapability::Create(h!("graphicsCaptureWithoutBorder"))
        .and_then(|cap| cap.CheckAccess())
        .map(|status| status.0)
        .unwrap_or_else(failure)
}
