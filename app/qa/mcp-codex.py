"""Exercise the real Codex app server without an account, a model or personal files."""
import argparse
import json
import os
from pathlib import Path
import queue
import subprocess
import threading
import time

parser=argparse.ArgumentParser()
parser.add_argument("--home",type=Path,required=True)
parser.add_argument("--codex",required=True)
args=parser.parse_args()
home=args.home.resolve()
assert (home/"isolated").is_file()
env=os.environ.copy()
for k in list(env):
    if any(s in k.upper() for s in ("KEY","SECRET","TOKEN","PASSWORD","CREDENTIAL","AUTH")):
        del env[k]
env.update(HOME=str(home),USERPROFILE=str(home),CODEX_HOME=str(home/".codex"))
cmd=[args.codex,"-c","project_doc_max_bytes=0"]
def run(*args):
    return subprocess.check_output(cmd+list(args),env=env,cwd=home,stderr=subprocess.DEVNULL,timeout=30)
print(run("--version").decode().strip())
assert b"lifeos" in run("mcp","list")
proc=subprocess.Popen(cmd+["app-server","--listen","stdio://"],cwd=home,env=env,
    stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL)
messages=queue.Queue()
def read():
    for line in proc.stdout:
        try: messages.put(json.loads(line))
        except ValueError: pass
    messages.put(None)
threading.Thread(target=read,daemon=True).start()

def rpc(method, params, id=None):
    data=dict(method=method,params=params)
    if id is not None:data["id"]=id
    proc.stdin.write((json.dumps(data)+"\n").encode())
    proc.stdin.flush()
    if id is None:return
    deadline=time.monotonic()+55
    while True:
        msg=messages.get(timeout=max(0.2,deadline-time.monotonic()))
        if msg is None:raise RuntimeError("Codex exited early")
        if msg.get("id")==id and "method" not in msg:
            if "error" in msg:
                raise RuntimeError(method+" failed: "+str(msg["error"].get("message",""))[:500])
            return msg["result"]

def tool(name,parameters,rid):
    r=rpc("mcpServer/tool/call",dict(threadId=tid,server="lifeos",tool=name,arguments=parameters),rid)
    assert "PRIVATECANARY" not in str(r) and "LIFEOS_MCP_GRANT" not in str(r)
    return r

try:
    rpc("initialize",{"clientInfo":{"name":"lifeos_qa","title":"LifeOS QA","version":"1.2.0"},"capabilities":{"experimentalApi":True}},1)
    rpc("initialized",{})
    tid=rpc("thread/start",{"cwd":str(home),"ephemeral":True,"approvalPolicy":"never","sandbox":"read-only"},2)["thread"]["id"]
    expected={"get_status","list_apps","get_timeline","search_history","read_moment","list_bookmarks","get_screenshot","open_moment"}
    for i in range(30):
        lst=rpc("mcpServerStatus/list",{"threadId":tid},10+i)
        item=next((x for x in lst["data"] if x["name"]=="lifeos"),None)
        if item and set(item["tools"])==expected:break
        time.sleep(0.6)
    else:raise RuntimeError("Codex did not discover all eight tools")
    print("Codex discovered all 8 LifeOS MCP tools",flush=True)
    status=tool("get_status",{},51)
    assert "available" in str(status),list(status)
    found=tool("search_history",{"keyword":"LIFEOS120"},52)
    assert "BUILD LIFEOS120" in str(found),list(found)
    denied=tool("search_history",{"keyword":"PRIVATECANARY","screen":2},53)
    assert "isError" in str(denied) and denied.get("isError",denied.get("result",{}).get("isError")) is True,list(denied)
    print("Codex real calls passed: status, scoped OCR, denied secondary screen")
finally:
    proc.stdin.close()
    try:proc.wait(timeout=6)
    except subprocess.TimeoutExpired:proc.terminate()
