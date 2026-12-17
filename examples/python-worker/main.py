"""A background worker: no port. Deploy with `ca deploy NAME --kind worker`."""

import time

n = 0
while True:
    n += 1
    print(f"worker tick {n}", flush=True)
    time.sleep(5)
