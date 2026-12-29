# Rig adapter contract tests

From the app directory on Linux, run the following with Python 3, Rust 1.97.1 or newer, pkg-config, OpenSSL and SQLite development files.

```sh
python3 qa/check-rig.py
```

The runner creates an isolated copy of the current app sources, adds Rig 0.47.2 with a dedicated Cargo.lock and changes the runtime selection in that copy. The Rig build removes the yoagent adapter, its unit tests and its entire dependency from the temporary source tree. Rig executes the requests. The Windows build keeps its original dependencies.

Ten existing tests run against this selection. A loopback HTTP fixture emits OpenAI-compatible SSE responses. Rig owns the conversation and tool loop. LifeOS enforces scope, checks prior roles, serves the actual application discovery and history tools and verifies references. The cases cover corrections, an initial miss, alternate tool choices, empty results, revalidation before seek, tool-disabled requests, cancellation, reopening stored history, transcript limits and a seven-question protocol exercise. Names containing `yoagent` identify reused tests. The runner fails if any named test disappears. These results measure integration and isolation. The replies from the loopback provider are scripted.

## Optional external comparison

An external run sends generated questions and synthetic tool results to the explicitly selected provider. This can incur API charges. Keep credentials out of the checkout. Set `LIFEOS_BASE_URL`, `LIFEOS_MODEL` and, if needed, `LIFEOS_API_KEY` in the test process environment. Use a trusted HTTPS service or loopback endpoint supporting OpenAI Chat Completions with SSE and tools. The extra mode is disabled in CI.

```sh
python3 qa/check-rig.py --runtime rig --external quick
python3 qa/check-rig.py --runtime yoagent --external quick
python3 qa/check-rig.py --runtime rig --external evaluate
python3 qa/check-rig.py --runtime yoagent --external evaluate
```

Each command requests a separate run. Quick uses seven generated questions. Evaluate uses the 200-case inventory with both adapters in text-only mode. The 30 visual cases are marked unsupported. Read the numeric reports in the current directory, named `LifeOS-<runtime>-<mode>.json`. Running a command successfully does not imply a perfect model score. The script refuses to overwrite existing results. The optional tests receive the explicitly configured endpoint and use temporary synthetic archives. They do not read desktop history or saved model settings.

## Scope of this proof

The Rig adapter keeps whole pairs within a conservative byte allowance and preserves separate user supplements. It accepts text and scoped tools. It rejects vision, attachments, account preferences, model summaries and live intervention. Rig streams response events internally. The adapter publishes tool progress and the final answer only. No desktop runtime switch is installed. A production swap would still require equivalent image consent, long-lived session behavior, interactive updates and Windows performance testing.
