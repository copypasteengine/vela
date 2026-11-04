#!/usr/bin/env python3
"""Read-only process-tree sampler. Does not operate proxy, VPN, sleep or sync.
Example: python3 scripts/profile-stability.py --pid 123 --hours 24 --out /tmp/vela-soak
Supply the helper/WebView PIDs separately when the OS hosts them outside the app tree.
"""
import argparse
import ctypes as C
import datetime as dt
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import time


def process_tree():
    if sys.platform == 'win32':
        text = subprocess.check_output(['powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
            "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name | ConvertTo-Json -Compress"], timeout=10, text=True)
        data = json.loads(text)
        if isinstance(data, dict): data = [data]
        return {int(p['ProcessId']): (int(p['ParentProcessId']), p['Name']) for p in data}
    text = subprocess.check_output(['ps', '-axo', 'pid=,ppid=,comm='], text=True, timeout=5)
    return {int(parts[0]): (int(parts[1]), Path(parts[2]).name) for line in text.splitlines() if len(parts := line.strip().split(None, 2)) == 3}


if sys.platform == 'darwin':
    class RUsage(C.Structure):
        _fields_ = [('uuid', C.c_uint8 * 16)] + [(name, C.c_uint64) for name in [
            'user', 'system', 'idle', 'interrupts', 'pageins', 'wired', 'rss', 'footprint', 'start', 'exit',
            'child_user', 'child_system', 'child_idle', 'child_interrupts', 'child_pageins', 'child_elapsed', 'read', 'written']]
    native = C.CDLL('/usr/lib/libproc.dylib', use_errno=True)
    native.proc_pid_rusage.argtypes = [C.c_int, C.c_int, C.c_void_p]
    native.proc_pid_rusage.restype = C.c_int
    def counters(pid):
        info = RUsage()
        if native.proc_pid_rusage(pid, 2, C.byref(info)) != 0: raise PermissionError(C.get_errno())
        return dict(start=str(info.start), cpu_ns=info.user + info.system, rss=info.rss,
                    footprint=info.footprint, read=info.read, written=info.written)
elif sys.platform == 'linux':
    def counters(pid):
        stat = Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()
        ticks = os.sysconf('SC_CLK_TCK')
        io = {}
        try: io = dict(line.split(':', 1) for line in Path(f'/proc/{pid}/io').read_text().splitlines())
        except (PermissionError, FileNotFoundError): pass
        return dict(start=stat[19], cpu_ns=int((int(stat[11]) + int(stat[12])) * 1e9 / ticks),
                    rss=int(stat[21]) * os.sysconf('SC_PAGE_SIZE'), footprint=None,
                    read=int(io['read_bytes']) if 'read_bytes' in io else None,
                    written=int(io['write_bytes']) if 'write_bytes' in io else None)
elif sys.platform == 'win32':
    from ctypes import wintypes as W
    native = C.WinDLL('kernel32', use_last_error=True)
    native.OpenProcess.argtypes = [W.DWORD, W.BOOL, W.DWORD]; native.OpenProcess.restype = W.HANDLE
    native.CloseHandle.argtypes = [W.HANDLE]
    native.GetProcessTimes.argtypes = [W.HANDLE] + [C.POINTER(W.FILETIME)] * 4
    class IO(C.Structure): _fields_ = [(name, C.c_uint64) for name in ['read_ops', 'write_ops', 'other_ops', 'read', 'written', 'other']]
    class Memory(C.Structure):
        _fields_ = [('cb', W.DWORD), ('faults', W.DWORD)] + [(name, C.c_size_t) for name in ['peak_rss', 'rss', 'peak_paged', 'paged', 'peak_nonpaged', 'nonpaged', 'pagefile', 'peak_pagefile', 'private']]
    native.GetProcessIoCounters.argtypes = [W.HANDLE, C.POINTER(IO)]
    psapi = C.WinDLL('psapi', use_last_error=True)
    psapi.GetProcessMemoryInfo.argtypes = [W.HANDLE, C.POINTER(Memory), W.DWORD]
    def counters(pid):
        handle = native.OpenProcess(0x1000 | 0x10, False, pid)
        if not handle: raise PermissionError(C.get_last_error())
        try:
            times = [W.FILETIME() for _ in range(4)]
            if not native.GetProcessTimes(handle, *[C.byref(t) for t in times]): raise OSError(C.get_last_error())
            number = lambda t: (t.dwHighDateTime << 32) | t.dwLowDateTime
            io, memory = IO(), Memory(); memory.cb = C.sizeof(memory)
            io_ok = native.GetProcessIoCounters(handle, C.byref(io))
            if not psapi.GetProcessMemoryInfo(handle, C.byref(memory), C.sizeof(memory)): raise OSError(C.get_last_error())
            return dict(start=str(number(times[0])), cpu_ns=(number(times[2]) + number(times[3])) * 100,
                        rss=memory.rss, footprint=memory.private, read=io.read if io_ok else None, written=io.written if io_ok else None)
        finally: native.CloseHandle(handle)
else:
    raise SystemExit('Unsupported platform')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--pid', action='append', type=int, required=True)
    parser.add_argument('--hours', type=float, default=24)
    parser.add_argument('--interval', type=float, default=5)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--phase-file', type=Path, help='Optional text file: foreground/background/large-connections/sleep/...')
    args = parser.parse_args()
    if args.hours <= 0 or args.interval < 1: parser.error('hours must be positive; interval must be at least 1 second')
    args.out.mkdir(parents=True, exist_ok=True)
    report = dict(schema=1, platform=sys.platform, started=dt.datetime.now(dt.timezone.utc).isoformat(), requestedHours=args.hours,
                  roots=args.pid, scope='Explicit PIDs and descendants. Detached helper/WebView services require separate --pid. No automatic network or UI scenarios.',
                  diskSemantics='Windows transfer bytes include non-disk I/O; macOS/Linux report physical disk I/O.', samples=0, gaps=0, complete=False, reason='running')
    started = time.monotonic(); wall_started = time.time(); previous_time = None; previous = {}; roots = {}; cpu = []; rss = []; phases = {}; reads = writes = 0
    path = args.out / 'samples.jsonl'
    if path.exists(): raise SystemExit('Output already contains samples; choose a new directory')
    try:
        with path.open('x', encoding='utf-8') as log:
            while time.monotonic() - started < args.hours * 3600:
                now = time.monotonic(); wall = time.time(); tree = process_tree(); selected = {pid for pid in args.pid if pid in tree}
                for pid in selected.copy():
                    try:
                        identity = counters(pid)['start']
                        if pid in roots and roots[pid] != identity: selected.remove(pid)
                        else: roots[pid] = identity
                    except (OSError, ValueError, KeyError): selected.remove(pid)
                if not selected: report['reason'] = 'all_target_processes_exited_or_unreadable'; break
                while True:
                    added = {pid for pid, (parent, _) in tree.items() if parent in selected} - selected
                    if not added: break
                    selected |= added
                phase = 'unspecified'
                if args.phase_file:
                    try: phase = args.phase_file.read_text(encoding='utf-8').strip()[:64] or phase
                    except OSError: pass
                rows = []; errors = []; next_previous = {}; total_cpu = 0; total_rss = 0
                for pid in sorted(selected):
                    try:
                        value = counters(pid); identity = (pid, value['start']); old = previous.get(identity)
                        row = dict(pid=pid, name=tree[pid][1], **value, cpuPercent=None, writeDelta=None, readDelta=None)
                        if old and previous_time:
                            row['cpuPercent'] = max(0, (value['cpu_ns'] - old['cpu_ns']) / ((now - previous_time) * 1e7)); total_cpu += row['cpuPercent']
                            for field, delta in [('read', 'readDelta'), ('written', 'writeDelta')]:
                                if value[field] is not None and old[field] is not None: row[delta] = max(0, value[field] - old[field])
                            reads += row['readDelta'] or 0; writes += row['writeDelta'] or 0
                        total_rss += value['rss']; next_previous[identity] = value; rows.append(row)
                    except (OSError, ValueError, KeyError) as error: errors.append(dict(pid=pid, type=type(error).__name__))
                gap = previous_time is not None and (now - previous_time > args.interval * 2 or wall - last_wall > args.interval * 2)
                report['gaps'] += int(gap); report['samples'] += 1
                sample = dict(at=dt.datetime.now(dt.timezone.utc).isoformat(), elapsed=now-started, phase=phase, gap=gap, processes=rows, errors=errors, rssBytes=total_rss, cpuPercent=total_cpu if previous_time else None)
                log.write(json.dumps(sample, ensure_ascii=False) + '\n'); log.flush()
                if previous_time is not None: cpu.append(total_cpu)
                rss.append(total_rss); phases[phase] = phases.get(phase, 0) + 1
                previous, previous_time, last_wall = next_previous, now, wall
                report.update(elapsedSeconds=now-started, wallSeconds=wall-wall_started, phases=phases, diskReadDelta=reads, diskWriteDelta=writes)
                (args.out / 'status.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
                time.sleep(min(args.interval, max(0, args.hours * 3600 - (time.monotonic() - started))))
            else: report.update(complete=True, reason='requested_duration_completed')
    except KeyboardInterrupt: report['reason'] = 'interrupted'
    finally:
        report.update(elapsedSeconds=time.monotonic()-started, wallSeconds=time.time()-wall_started, phases=phases, diskReadDelta=reads, diskWriteDelta=writes,
                      cpuMedian=statistics.median(cpu) if cpu else None, cpuP95=sorted(cpu)[min(len(cpu)-1, int(len(cpu)*.95))] if cpu else None,
                      rssPeak=max(rss) if rss else None, rssFirst=rss[0] if rss else None, rssLast=rss[-1] if rss else None)
        (args.out / 'status.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
        print(json.dumps(report, indent=2))

if __name__ == '__main__': main()
