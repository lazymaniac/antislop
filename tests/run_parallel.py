#!/usr/bin/env python3
"""Build every test target once, then run several test binaries at a time.

`cargo test` runs the binaries one after another, so one slow suite holds up
all others. Each binary still gets its own `run_test.py` environment, every
binary runs, and the exit status is nonzero when any of them fails.

    tests/run_parallel.py [--jobs N] [-- LIBTEST_ARGS...]
"""
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path
import argparse
import json
import os
import re
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parent.parent
RUNNER = ROOT / 'tests' / 'support' / 'run_test.py'
DURATIONS = ROOT / 'target' / 'test-durations.json'


def durations():
    try:
        return json.loads(DURATIONS.read_text())
    except (OSError, ValueError):
        return {}


def build(known):
    """Test executables, the longest of the previous run first, new ones before all."""
    command = ['./cargo.sh', 'test', '--locked', '--all-targets', '--no-run',
               '--message-format=json-render-diagnostics']
    result = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, text=True)
    if result.returncode:
        sys.exit(result.returncode)
    found = {}
    for line in result.stdout.splitlines():
        if not line.startswith('{'):
            continue
        message = json.loads(line)
        if message.get('executable') and message.get('profile', {}).get('test'):
            kind, name = message['target']['kind'][0], message['target']['name']
            found[message['executable']] = f'{name} ({kind})'
    return [(name, executable) for executable, name
            in sorted(found.items(), key=lambda item: -known.get(item[1], float('inf')))]


def run(name, executable, arguments, threads):
    env = os.environ | {'CARGO_MANIFEST_DIR': str(ROOT)}
    env.setdefault('RUST_TEST_THREADS', str(threads))
    started = time.monotonic()
    result = subprocess.run(
        [sys.executable, '-B', str(RUNNER), executable, *arguments],
        cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    return name, result.returncode, time.monotonic() - started, result.stdout.decode(errors='replace')


def main():
    cores = os.cpu_count() or 4
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--jobs', type=int, default=max(1, cores // 4),
                        help='test binaries at a time (default: a quarter of the cores)')
    parser.add_argument('arguments', nargs='*', help='passed to every test binary')
    options = parser.parse_args()
    # Each suite may use half of the cores: enough for a long one to finish
    # quickly, without letting every suite claim the whole machine.
    threads = max(2, cores // 2)
    failed = []
    known = durations()
    with ThreadPoolExecutor(options.jobs) as pool:
        running = [pool.submit(run, name, executable, options.arguments, threads)
                   for name, executable in build(known)]
        for finished in as_completed(running):
            name, status, seconds, output = finished.result()
            known[name] = round(seconds, 1)
            print(f"{'ok    ' if status == 0 else 'FAILED'} {name} {seconds:.1f}s", flush=True)
            if status:
                failed.append(name)
                print(output, flush=True)
                tests = sorted(set(re.findall(r'^test (\S+) \.\.\. FAILED', output, re.M)))
                failed[-1] += ': ' + (', '.join(tests) or f'exit {status}')
    if not options.arguments:
        DURATIONS.write_text(json.dumps(known, indent=1, sort_keys=True))
    for line in failed:
        print(f'failed {line}')
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
