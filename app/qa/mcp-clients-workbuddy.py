"""Exercise the official WorkBuddy client against an isolated LifeOS profile.

The model endpoint is a deterministic loopback fixture. Only the vendor client
can launch the server and send MCP messages. No personal account or model keys.
"""

import argparse
import hashlib
import http.server
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

CLI_SHA = '25c72b6d15a8c84f7ab28f6acf7a1da62ff4c3866e20b12840f41670f9ffc7b2'
TOOLS = {'get_status', 'search_history', 'read_moment', 'get_timeline', 'list_apps',
         'list_bookmarks', 'get_screenshot', 'open_moment'}


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def observe(exe, log):
    """Byte-for-byte stdio relay. Record only protocol milestones, no payloads."""
    require(re.fullmatch(r'[0-9a-fA-F]{64}', os.environ.get('LIFEOS_MCP_GRANT', '')),
            'Missing pairing grant in the launched server')
    child = subprocess.Popen([str(exe), '--mcp', '--client', 'workbuddy'],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.DEVNULL)

    def pump(source, dest, sending):
        try:
            for raw in source:
                obj = json.loads(raw)
                flag = None
                if sending:
                    if obj.get('method') in ('initialize', 'notifications/initialized', 'tools/list'):
                        flag = obj['method']
                else:
                    result = obj.get('result', {})
                    if result.get('serverInfo', {}).get('name') == 'lifeos':
                        flag = 'lifeos'
                    if 'tools' in result:
                        names = [t['name'] for t in result['tools']]
                        if len(names) == len(TOOLS) and set(names) == TOOLS:
                            flag = 'all-eight-tools'
                if flag:
                    with log.open('a', encoding='ascii') as f:
                        print(flag, file=f)
                dest.write(raw)
                dest.flush()
        except (OSError, ValueError):
            pass
        finally:
            dest.close()

    relay = threading.Thread(target=pump, args=(sys.stdin.buffer, child.stdin, True), daemon=True)
    relay.start()
    pump(child.stdout, sys.stdout.buffer, False)
    child.wait(timeout=10)


def client(cli, home, folder, cwd, args):
    # No real login/profile or GitHub Actions credentials in the client env.
    copy = {'systemroot', 'windir', 'comspec', 'pathext', 'path', 'os', 'programfiles',
            'programfiles(x86)', 'systemdrive', 'processor_architecture', 'number_of_processors'}
    env = {k: v for k, v in os.environ.items() if k.lower() in copy}
    # The desktop launcher directs its bundled runtime to the WorkBuddy
    # profile through both variables. Bare CLI defaults to CodeBuddy.
    env.update(HOME=str(home), USERPROFILE=str(home), LANG='en_US.UTF-8',
               TEMP=str(cwd), TMP=str(cwd), TMPDIR=str(cwd),
               APPDATA=str(home / 'AppData' / 'Roaming'), LOCALAPPDATA=str(home / 'AppData' / 'Local'),
               CODEBUDDY_CONFIG_DIR=str(folder), WORKBUDDY_CONFIG_DIR=str(folder),
               NO_COLOR='1', PYTHONUTF8='1')
    if os.name != 'nt' and (home / 'isolated').is_file():
        env['LIFEOS_CLIENT_FIXTURE'] = str(home)
    for key in ['APPDATA', 'LOCALAPPDATA']:
        Path(env[key]).mkdir(parents=True, exist_ok=True)
    env['CODEBUDDY_FIRST_RUN_MCP_PREWAIT_TIMEOUT_MS'] = '20000'
    return subprocess.run([shutil.which('node'), str(cli), *args], cwd=cwd,
                          stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          env=env, timeout=90)


def run_client(cli, home, folder, cwd):
    proc = client(cli, home, folder, cwd, ['mcp', 'list'])
    text = re.sub(r'\x1b\[[0-9;]*m', '', proc.stdout.decode('utf-8', 'replace'))
    rows = [line for line in text.splitlines() if line.strip().startswith('lifeos:')]
    require(proc.returncode == 0 and any(re.search(r'✓\s*Connected|✓\s*已连接', x, re.I) for x in rows),
            f'WorkBuddy did not report a connected LifeOS server (exit {proc.returncode}, '
            f'server recognized: {bool(rows)}). Client details withheld.')


STATUS = 'mcp__lifeos__get_status'
SEARCH = 'mcp__lifeos__search_history'
TIMELINE = 'mcp__lifeos__get_timeline'
PLAN = [
    ('ToolSearch', {'queries': ['lifeos get_status', 'lifeos search_history', 'lifeos get_timeline']}),
    ('DeferExecuteTool', {'toolName': STATUS, 'params': {}}),
    ('DeferExecuteTool', {'toolName': SEARCH, 'params': {'keyword': 'LIFEOS120'}}),
    ('DeferExecuteTool', {'toolName': SEARCH, 'params': {'keyword': 'PRIVATECANARY', 'screen': 2}}),
    ('DeferExecuteTool', {'toolName': TIMELINE, 'params': {'strategy': 'sequence', 'screen': 1}}),
    ('DeferExecuteTool', {'toolName': TIMELINE, 'params': {'strategy': 'sequence', 'screen': 1, 'include_clues': True}}),
]


class ScriptedEndpoint(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        if self.path != '/v1/chat/completions' or int(self.headers['content-length']) > 1024 * 1024:
            self.send_error(400)
            return
        body = self.rfile.read(int(self.headers['content-length']))
        if any(x in body or x in self.headers.as_bytes() for x in
               (self.server.grant, b'LIFEOS_MCP_GRANT')):
            self.server.leaked = True
            self.send_error(400)
            return
        data = json.loads(body)
        replies = [m['content'] for m in data['messages'] if m.get('role') == 'tool']
        step = len(replies)
        call = step < len(PLAN)
        if step == len(PLAN):
            # Inspect the replies *returned by WorkBuddy to its configured
            # model*. Never trust claimed success in prose or print any text.
            try:
                status, results = (json.loads(v) for v in replies[1:3])
                sequence = json.loads(replies[4])
                self.server.verified = (
                    'available' in status and 'indexing_enabled' in status
                    and any('BUILD LIFEOS120' in row.get('text', '') for row in results['items'])
                    and '超出本次授权' in replies[3] and 'PRIVATECANARY' not in replies[3]
                    and [row['role'] for row in sequence['items']] == ['before', 'center', 'after']
                    and not sequence['missing'] and 'clues' not in sequence
                    and all(row['screen'] == 1 and 'text' not in row for row in sequence['items'])
                    and '超出本次授权' in replies[5] and 'PRIVATECANARY' not in replies[5])
            except (TypeError, KeyError, ValueError):
                self.server.verified = False
        delta = {'role': 'assistant', 'content': 'ok'}
        if call:
            name, params = PLAN[step]
            if params.get('toolName') == TIMELINE:
                center = json.loads(replies[2])['items'][0]['at']
                params = dict(params, params=dict(params['params'], at=center))
            delta.update(content=None, tool_calls=[{
                'index': 0, 'id': f'call_{step}', 'type': 'function',
                'function': {'name': name, 'arguments': json.dumps(params)}}])
        msg = {'id': 'chatcmpl-qa', 'object': 'chat.completion.chunk',
               'created': int(time.time()), 'model': 'qa-model',
               'choices': [{'delta': delta, 'index': 0, 'finish_reason': None}]}
        body = 'data: ' + json.dumps(msg) + '\n\n'
        msg['choices'][0].update(delta={}, finish_reason='tool_calls' if call else 'stop')
        body = (body + 'data: ' + json.dumps(msg) + '\n\ndata: [DONE]\n\n').encode()
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def check_calls(cli, home, original, work):
    folder = work / 'scripted'
    folder.mkdir()
    shutil.copyfile(original, folder / 'mcp.json')
    with http.server.ThreadingHTTPServer(('127.0.0.1', 0), ScriptedEndpoint) as server:
        server.verified = False
        server.leaked = False
        settings = json.loads(original.read_bytes())['mcpServers']['lifeos']
        server.grant = settings['env']['LIFEOS_MCP_GRANT'].encode('ascii')
        model = {'id': 'qa-model', 'name': 'Local fixture', 'vendor': 'OpenAI',
                 'url': f'http://127.0.0.1:{server.server_port}/v1/chat/completions',
                 'apiKey': 'loopback-fixture', 'supportsToolCall': True,
                 'maxInputTokens': 128000, 'maxOutputTokens': 4096}
        (folder / 'models.json').write_text(json.dumps({'models': [model]}), encoding='utf-8')
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            # No built-in shell, file or browser tools. Only three read-only MCP
            # actions can be selected by our fixed, synthetic chat endpoint.
            args = ['--model', 'qa-model', '--output-format', 'stream-json', '--verbose',
                    '--max-turns', '8', '--allowedTools', 'ToolSearch', 'DeferExecuteTool',
                    STATUS, SEARCH, TIMELINE, '--tools', 'ToolSearch,DeferExecuteTool', '-p',
                    'Check the connection and test scoped LifeOS search.']
            result = client(cli, home, folder, work, args)
            require(not server.leaked, 'Unexpected LifeOS grant in model request')
            require(result.returncode == 0 and server.verified,
                    f'WorkBuddy scoped tool calls not verified (exit {result.returncode})')
        finally:
            server.shutdown()
    print('WorkBuddy real MCP calls passed: status, scoped OCR, sequence, denied ungranted hints and secondary screen '
          'without sending pairing grant to scripted localhost model (synthetic data)')


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--cli', type=Path, required=True)
    p.add_argument('--exe', type=Path, required=True)
    p.add_argument('--home', type=Path, required=True)
    args = p.parse_args()
    cli, exe, home = (path.resolve(strict=True) for path in (args.cli, args.exe, args.home))
    require(home != Path.home().resolve(), 'Refusing to use a real user profile')
    require((home / 'isolated').is_file(), 'Missing isolated profile marker')
    require(hashlib.sha256(cli.read_bytes()).hexdigest() == CLI_SHA, 'Unexpected WorkBuddy client')
    require(shutil.which('node'), 'Node is required for this isolated QA run')
    folder = home / '.workbuddy'
    original = folder / 'mcp.json'
    config = json.loads(original.read_bytes())
    require(list(config) == ['mcpServers'] and list(config['mcpServers']) == ['lifeos'],
            'Use a fresh isolated WorkBuddy profile')
    entry = config['mcpServers']['lifeos']
    require(set(entry) == {'command', 'args', 'env'} and Path(entry['command']).samefile(exe)
            and entry['args'] == ['--mcp', '--client', 'workbuddy']
            and list(entry['env']) == ['LIFEOS_MCP_GRANT']
            and re.fullmatch(r'[0-9a-fA-F]{64}', entry['env']['LIFEOS_MCP_GRANT']),
            'Unexpected LifeOS test registration')
    with tempfile.TemporaryDirectory(prefix='workbuddy-qa-') as td:
        work = Path(td)
        run_client(cli, home, folder, work)
        print('WorkBuddy Desktop 5.13.2 bundled runtime, native LifeOS configuration: Connected')
        # Trace a second run under its own configuration, leaving the original intact.
        other = work / 'trace'
        other.mkdir()
        log = work / 'events'
        entry.update(command=sys.executable,
                     args=['-I', str(Path(__file__).resolve()), '--relay', str(exe), str(log)])
        (other / 'mcp.json').write_text(json.dumps(config, ensure_ascii=False), encoding='utf-8')
        run_client(cli, home, other, work)
        events = log.read_text(encoding='ascii').splitlines()
        expected = ['initialize', 'lifeos', 'notifications/initialized', 'tools/list', 'all-eight-tools']
        require(events[:len(expected)] == expected, 'Missing WorkBuddy MCP negotiation or tools')
        print('WorkBuddy verified grant delivery, initialize, initialized, tools/list and exactly 8 names')
        check_calls(cli, home, original, work)


if __name__ == '__main__':
    if sys.argv[1:2] == ['--relay']:
        observe(Path(sys.argv[2]), Path(sys.argv[3]))
    else:
        main()
