#!/usr/bin/env bash
# WSL Bash + Linux Python 3.9+ (stdlib only). Never relay backend output.
# start/status exit 0 iff every selected backend owns its loopback listener.
# Current invitation hosts rotate in place. An older Entwurf requires explicit restart.
set -euo pipefail
umask 077
apps=(Orchester Entwurf Sandkasten Selbstlauf)
usage() {
    echo 'Usage: bash hosts.sh {start|status|codes|stop} [Orchester|Entwurf|Sandkasten|Selbstlauf] | refresh APP' >&2
    exit 2
}
case ${1-} in
    start|status|stop) ;;
    panel|renew)
        # Private stdio bridge used by the loopback pairing panel. Never write
        # secrets to a terminal, a log file or a background shell.
        if [[ $# != 2 || -t 0 || -t 1 || -n ${SSH_CONNECTION-}${SSH_CLIENT-}${SSH_TTY-} ]]; then exit 2; fi
        IFS= read -r handshake
        [[ $handshake == 'orchester-local-panel-v1' ]] || exit 2 ;;
    codes)
        if [[ ! -t 0 || ! -t 1 || -n ${SSH_CONNECTION-}${SSH_CLIENT-}${SSH_TTY-} ]]; then
            echo 'codes requires a local interactive terminal' >&2
            exit 2
        fi ;;
    refresh) (( $# == 2 )) || usage ;;
    *) usage ;;
esac
if (( $# == 2 )); then
    case $2 in
        Orchester|Entwurf|Sandkasten|Selbstlauf) apps=("$2") ;;
        *) usage ;;
    esac
elif (( $# != 1 )); then
    usage
fi

export LAN_PROJECT_ROOT="${LAN_PROJECT_ROOT:-$HOME/project}"
export ORCHESTER_ROOT="${ORCHESTER_ROOT:-$LAN_PROJECT_ROOT/Orchester}"
export ENTWURF_ROOT="${ENTWURF_ROOT:-$LAN_PROJECT_ROOT/Entwurf}"
export SANDKASTEN_ROOT="${SANDKASTEN_ROOT:-$LAN_PROJECT_ROOT/Sandkasten}"
export SELBSTLAUF_ROOT="${SELBSTLAUF_ROOT:-$LAN_PROJECT_ROOT/Selbstlauf}"
export PATH="$HOME/.nvm/versions/node/v22.18.0/bin:$PATH"

# Keep stdin attached to the caller for the terminal check. Linux pidfds let
# stop signal exactly the task checked in /proc even if it exits mid-command.
exec /usr/bin/python3 -I /dev/fd/3 "$1" "${apps[@]}" 3<<'PY'
import fcntl
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import select
import signal
import stat
import subprocess
import sys
import time

PORTS = dict(Orchester=27337, Entwurf=48125, Sandkasten=28082, Selbstlauf=48922)
TOKEN = Path('/tmp/orchester-sandkasten-android.token')
STATE = Path(os.getenv('XDG_STATE_HOME') or Path.home()/'.local/state')/'orchester-lan'
ACTION = sys.argv[1]
HOST = '127.0.0.1'


class HostError(Exception):
    """Only constant, non-sensitive diagnostics may reach the caller."""


def listeners(port):
    for table in ('tcp', 'tcp6'):
        for line in Path('/proc/net', table).read_text().splitlines()[1:]:
            fields = line.split()
            address, number = fields[1].split(':')
            if fields[3] == '0A' and int(number, 16) == port:
                yield address, fields[9]


def owns_port(pid, port):
    entries = list(listeners(port))
    if len(entries) != 1 or entries[0][0] != '0100007F':
        return False
    inode = entries[0][1]
    for fd in Path(f'/proc/{pid}/fd').iterdir():
        try:
            if os.readlink(fd) == f'socket:[{inode}]':
                return True
        except FileNotFoundError:
            pass
    return False


def birth(pid):
    # comm may itself contain spaces or parentheses. Field 22 is starttime.
    fields = Path(f'/proc/{pid}/stat').read_bytes().rsplit(b') ', 1)[1].split()
    return None if fields[0] in (b'Z', b'X') else int(fields[19])


def owned(record):
    if not record:
        return False
    pid = record['pid']
    try:
        if pid <= 1 or birth(pid) != record['start'] or os.getsid(pid) != pid:
            return False
        env = Path(f'/proc/{pid}/environ').read_bytes().split(b'\0')
        return ('ORCHESTER_LAN_INSTANCE=' + record['instance']).encode() in env
    except (ProcessLookupError, FileNotFoundError):
        return False


def terminate(record):
    if not owned(record):
        return
    try:
        fd = os.pidfd_open(record['pid'])
        try:
            if not owned(record):
                return
            signal.pidfd_send_signal(fd, signal.SIGTERM)
            if not select.select([fd], [], [], 7)[0]:
                signal.pidfd_send_signal(fd, signal.SIGKILL)
                if not select.select([fd], [], [], 2)[0]:
                    raise HostError('stop timed out')
        finally:
            os.close(fd)
    except ProcessLookupError:
        pass


def token_identity():
    try:
        info = TOKEN.lstat()
    except FileNotFoundError:
        return None
    if (info.st_uid != os.getuid() or info.st_mode != stat.S_IFREG | 0o600
            or info.st_nlink != 1 or info.st_size != 65):
        raise HostError('unexpected Sandkasten credential file')
    return [info.st_dev, info.st_ino, info.st_ctime_ns]


def gateway_token(expected):
    fd = os.open(TOKEN, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, 'rb') as source:
        info = os.fstat(fd)
        if [info.st_dev, info.st_ino, info.st_ctime_ns] != expected:
            raise HostError('credential changed')
        raw = source.read(66)
    if not re.fullmatch(rb'[a-f0-9]{64}\n', raw):
        raise HostError('credential unavailable')
    return raw[:-1].decode('ascii')


def launch_spec(app, env):
    root = Path(env[app.upper() + '_ROOT']).resolve()
    port = str(PORTS[app])
    if app == 'Orchester':
        return root, [root/'target/debug/orchester', 'remote', '--workspace', root,
                      '--allow-root', Path(env['LAN_PROJECT_ROOT']).resolve(),
                      '--bind', HOST, '--port', port]
    if app == 'Entwurf':
        binary = root/'target/debug/entwurf-mobile'
        args = [binary, '--root', root/'artifacts/mobile-projects', '--port', port]
        # Version 0.1.1 printed an invitation at startup only. Probe the
        # selected binary before opening an invitation-control pipe.
        help_text = subprocess.run([binary, '--help'], cwd=root, env=env,
                                   stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                   stderr=subprocess.DEVNULL, timeout=4, check=False)
        if help_text.returncode == 0 and b'--pairing-stdin' in help_text.stdout:
            args.append('--pairing-stdin')
        return root, args
    if app == 'Sandkasten':
        if any(listeners(18082)) or os.path.lexists(TOKEN):
            raise HostError('legacy port or credential already in use')
        env['SANDKASTEN_LAN_BACKEND_PORT'] = port
        cwd = root/'.sandkasten/android-live'
        if not (root/'apps/mobile/scripts/live-gateway.mjs').is_file():
            raise HostError('gateway missing')
        cwd.mkdir(parents=True, exist_ok=True)
        return cwd, ['node', root/'apps/mobile/scripts/live-gateway.mjs']
    # --remote persists settings. Give this instance its own watchdog state.
    env.pop('LOCALAPPDATA', None)
    env['XDG_STATE_HOME'] = str(STATE/'watchdog')
    return root, ['node', 'apps/cli/dist/src/index.js', '--remote',
                  '--remote-bind', HOST, '--remote-port', port]


class Backend:
    def __init__(self, app):
        self.app = app
        self.port = PORTS[app]
        self.log = STATE/(app + '.log')
        self.fifo = STATE/(app + '.stdin')
        self.meta = STATE/(app + '.json')
        self.record = json.loads(self.meta.read_text()) if self.meta.exists() else {}
        if self.record and not self.record['instance'].startswith(app + '-'):
            raise HostError('invalid instance record')

    def save(self):
        tmp = self.meta.with_suffix('.new')
        tmp.write_text(json.dumps(self.record))
        tmp.replace(self.meta)

    def ready(self):
        if not owned(self.record) or not owns_port(self.record['pid'], self.port):
            return False
        if self.app == 'Sandkasten':
            return (not any(listeners(18082)) and self.record.get('file') is not None
                    and self.record['file'] == token_identity())
        return True

    def stop(self):
        terminate(self.record)
        if (self.app == 'Sandkasten' and self.record.get('file')
                and not any(listeners(18082)) and not any(listeners(self.port))
                and self.record['file'] == token_identity()):
            TOKEN.unlink()
        for path in (self.log, self.fifo, self.meta):
            path.unlink(missing_ok=True)
        self.record = {}

    def start(self):
        if owned(self.record):
            if not self.ready():
                raise HostError('managed process not ready')
            return
        self.stop()
        if any(listeners(self.port)):
            raise HostError('port occupied')
        instance = self.app + '-' + secrets.token_hex(16)
        env = dict(os.environ, ORCHESTER_LAN_INSTANCE=instance)
        cwd, args = launch_spec(self.app, env)
        stdin = subprocess.DEVNULL
        child = None
        try:
            if self.app == 'Orchester' or '--pairing-stdin' in args:
                os.mkfifo(self.fifo, 0o600)
                # Linux O_RDWR holds the write end open across shell exits.
                stdin = os.open(self.fifo, os.O_RDWR)
            with self.log.open('xb') as log:
                child = subprocess.Popen(args, cwd=cwd, env=env, start_new_session=True,
                                         stdin=stdin, stdout=log, stderr=log)
            self.record = dict(pid=child.pid, start=birth(child.pid), instance=instance,
                               launched=int(time.time()), invitation_pipe=stdin >= 0)
            self.save()
            deadline = time.monotonic() + 15
            while child.poll() is None and time.monotonic() < deadline:
                if owns_port(child.pid, self.port):
                    if self.app == 'Sandkasten' and not self.record.get('file'):
                        self.record['file'] = token_identity()
                        self.save()
                    if self.ready() and self.announced():
                        return
                time.sleep(.1)
            raise HostError('startup failed')
        except BaseException:
            # Only this unreaped Popen child can have this PID.
            if child and child.poll() is None:
                child.terminate()
                try:
                    child.wait(7)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()
            self.stop()
            raise
        finally:
            if stdin >= 0:
                os.close(stdin)

    def output(self, offset=0):
        with self.log.open('rb') as source:
            source.seek(offset)
            return source.read().decode('utf-8', 'replace')

    def announced(self):
        # Some services bind before completing initialization (e.g. watchdog).
        if self.app == 'Sandkasten':
            return 'Android live gateway ready' in self.output()
        if self.app == 'Orchester':
            return bool(self.orchester_code())
        if self.app == 'Entwurf':
            return 'Pairing code:' in self.output()
        return 'pairing code expires at:' in self.output()

    def watchdog(self, refresh):
        match = re.search(r'^watchdog listening at http://127\.0\.0\.1:(\d+)', self.output(), re.M)
        if not match or not owns_port(self.record['pid'], int(match[1])):
            raise HostError('local management unavailable')
        client = http.client.HTTPConnection(HOST, int(match[1]), timeout=3)
        try:
            client.request('POST' if refresh else 'GET',
                           '/api/remote/pairing' if refresh else '/api/remote',
                           headers={'Origin': match[0].split()[-1]})
            reply = client.getresponse()
            if reply.status != 200:
                raise HostError('local management unavailable')
            pairing = json.load(reply)['pairing']
            return pairing['code'], pairing['expiresAtMs'] / 1000
        finally:
            client.close()

    def legacy_entwurf(self):
        if self.app != 'Entwurf':
            return False
        if 'invitation_pipe' in self.record:
            return not self.record['invitation_pipe']
        # Existing records predate the capability bit. Only a managed FIFO
        # and the timestamped message together identify the new protocol.
        return not self.fifo.is_fifo() or self.entwurf_code() is None

    def refresh(self):
        if self.legacy_entwurf():
            # Only an explicit terminal refresh can stop a legacy host.
            self.stop()
            self.start()
            return
        if self.app in ('Orchester', 'Entwurf'):
            offset = self.log.stat().st_size
            fd = os.open(self.fifo, os.O_WRONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
            try:
                os.write(fd, b'pair\n')
            finally:
                os.close(fd)
            for _ in range(40):
                if (self.entwurf_code(offset) if self.app == 'Entwurf'
                        else self.orchester_invitation(offset)):
                    return
                time.sleep(.05)
            raise HostError('pair command timed out')
        if self.app == 'Selbstlauf':
            self.watchdog(True)
        else:
            # Sandkasten issues credentials only at startup.
            self.stop()
            self.start()

    def json_events(self, offset=0):
        text = self.output(offset)
        decoder = json.JSONDecoder()
        events, position = [], 0
        while True:
            start = text.find('{', position)
            if start < 0:
                break
            try:
                value, end = decoder.raw_decode(text, start)
            except ValueError:
                position = start + 1
                continue
            if isinstance(value, dict) and isinstance(value.get('event'), str):
                events.append(value)
            position = end
        return events

    def orchester_invitation(self, offset=0):
        invitation = state = None
        for event in self.json_events(offset):
            kind = event.get('event')
            if kind in ('listening', 'pairing'):
                code = event.get('pairing_code')
                expires = event.get('pairing_expires_at')
                if (isinstance(code, str) and re.fullmatch(r'[a-f0-9]{12}', code)
                        and type(expires) is int and expires > 0):
                    invitation, state = (code, expires), 'active'
            elif kind == 'pairing_used':
                if state != 'active' or invitation is None:
                    continue
                code = event.get('pairing_code')
                expires = event.get('pairing_expires_at')
                if ((code is None or code == invitation[0])
                        and (expires is None or expires == invitation[1])):
                    state = 'used'
            elif kind == 'pairing_closed':
                state = 'closed'
        if invitation is None:
            return None
        return state, invitation[0], invitation[1]

    def orchester_code(self, offset=0):
        current = self.orchester_invitation(offset)
        if current and current[0] == 'active':
            return current[1], current[2]

    def entwurf_code(self, offset=0):
        pairs = re.findall(r'Pairing code: (\d{6}) \(expires in \d+ seconds\) expires_at=(\d+)',
                           self.output(offset))
        if pairs:
            return pairs[-1][0], int(pairs[-1][1])

    def invitation(self):
        if self.app == 'Sandkasten':
            return 'active', gateway_token(self.record['file']), None
        if self.app == 'Orchester':
            current = self.orchester_invitation()
            if not current:
                raise HostError('code unavailable')
            return current
        if self.app == 'Entwurf':
            pair = self.entwurf_code()
            if pair:
                return 'active', pair[0], pair[1]
            legacy = re.search(r'Pairing code: (\d{6}) \(expires in (\d+) seconds\)', self.output())
            if not legacy or not self.legacy_entwurf():
                raise HostError('code unavailable')
            return 'active', legacy[1], self.record['launched'] + int(legacy[2])
        code, expires = self.watchdog(False)
        if not re.fullmatch(r'[0-9]{6}', code):
            raise HostError('code unavailable')
        return 'active', code, expires

    def pair_data(self):
        state, code, expires = self.invitation()
        if state != 'active':
            raise HostError('code unavailable')
        return code, expires

    def panel(self, rotate):
        legacy = self.legacy_entwurf()
        if rotate and legacy:
            return json.dumps({'restartRequired': True})
        if rotate:
            if self.app == 'Sandkasten':
                raise HostError('restart required')
            self.refresh()
        state, code, expires = self.invitation()
        now = time.time()
        if state != 'active':
            return json.dumps({state: True})
        if expires is not None and expires <= now:
            # Rotating these apps' expired codes preserves existing devices.
            if legacy:
                return json.dumps({'restartRequired': True})
            if not rotate and self.app in ('Orchester', 'Selbstlauf', 'Entwurf'):
                return self.panel(True)
            return json.dumps({'expired': True})
        # Return the stable backend invitation expiry so repeated shows keep
        # the same QR digest. Only the UI countdown is capped.
        expires_at = expires if expires is not None else now + 300
        return json.dumps({'code': code, 'expiresAt': int(expires_at * 1000)})

    def codes(self):
        state, code, expires = self.invitation()
        if state != 'active':
            return f'{state} (refresh required)'
        if expires is None:
            return code + '  valid until stop or restart'
        stamp = time.strftime('%Y-%m-%d %H:%M:%S %Z', time.localtime(expires))
        if time.time() >= expires:
            return f'expired {stamp} (refresh required)'
        return f'{code}  expires {stamp} (single use)'

    def run(self):
        if ACTION == 'stop':
            self.stop()
            return 'stopped'
        if ACTION in ('panel', 'renew'):
            # An explicit local show/renew click can repair a stopped WSL
            # backend. start() checks PID identity, ownership and the exact
            # socket under the process lock. Passive probes never start it.
            cold = not self.ready()
            if cold:
                self.start()
            return self.panel(ACTION == 'renew' and not cold)
        if ACTION == 'start':
            self.start()
        elif not self.ready():
            raise HostError('not ready' if owned(self.record) else 'stopped')
        if ACTION == 'codes':
            return self.codes()
        if ACTION == 'refresh':
            self.refresh()
            return 'refreshed'
        return 'running'


def main():
    if ACTION == 'codes' and (os.ttyname(0) != os.ttyname(1) or os.tcgetpgrp(1) != os.getpgrp()):
        raise HostError('codes requires a foreground terminal')
    if not STATE.is_absolute():
        raise HostError('absolute state path required')
    STATE.mkdir(mode=0o700, parents=True, exist_ok=True)
    info = STATE.lstat()
    if info.st_uid != os.getuid() or info.st_mode != stat.S_IFDIR | 0o700:
        raise HostError('private state directory required')
    failed = False
    with (STATE/'.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        for app in sys.argv[2:]:
            try:
                status = Backend(app).run()
            except HostError as exc:
                status = str(exc)
                failed = True
            except Exception:
                status = 'operation failed'
                failed = True
            if ACTION in ('panel', 'renew'):
                if not failed:
                    print(status, flush=True)
            else:
                print(f'{app} {HOST}:{PORTS[app]} {status}', flush=True)
    return int(failed)


signal.signal(signal.SIGHUP, signal.SIG_IGN)
try:
    sys.exit(main())
except HostError as exc:
    sys.exit(str(exc))
except Exception:
    sys.exit('hosts: private state or terminal unavailable')
PY
