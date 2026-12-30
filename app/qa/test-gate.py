"""A renamed/missing filtered Rust test is an acceptance failure."""
import re
import subprocess
import sys


def run(options):
    command = ["cargo", "test", "--locked", *options]
    job = subprocess.Popen(command, stdout=subprocess.PIPE)
    count = 0
    for line in job.stdout:
        sys.stdout.buffer.write(line)
        sys.stdout.buffer.flush()
        match = re.search(rb"test result: ok\. (\d+) passed\b", line)
        if match:
            count += int(match[1])
    if job.wait():
        raise SystemExit(job.returncode)
    if not count:
        raise SystemExit(f"Required test did not run: {command}")


if __name__ == "__main__":
    run(sys.argv[1:])
