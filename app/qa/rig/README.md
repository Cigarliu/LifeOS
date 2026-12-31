# LifeOS 1.2.0 · Rig adapter contract tests

From the app directory on Linux, run the following with Python 3, Rust 1.97.1 or newer, pkg-config, OpenSSL and SQLite development files.

```sh
python3 qa/check-rig.py --runtime rig
python3 qa/check-rig.py --runtime yoagent
```

The runner creates an isolated copy of the current app sources, adds Rig 0.47.2 with a dedicated Cargo.lock and changes the runtime selection in that copy. The Rig build removes the yoagent adapter, its unit tests and its entire dependency from the temporary source tree. Rig executes the requests. The Windows build keeps its original dependencies.

Both commands select the same host contract tests. The yoagent build also runs tests for capabilities that are unavailable in this Rig adapter. A loopback HTTP fixture emits scripted OpenAI-compatible SSE responses. Each framework owns its conversation and tool loop. LifeOS prepares the authorized prompt and prior roles, supplies scoped tools, and verifies references before navigation. The tests cover corrections, alternate tool choices, empty results, tool-disabled requests, cancellation, reopening stored history, transcript limits and an eight-question protocol exercise. The runner fails if a named test disappears. Some reused test names contain `yoagent` even in the Rig build.

One case records a localized product name at the selected time, with no matching OCR. A four-frame sample ends before that time. The test checks that the model receives the separate process observation and the sample limits and can request a fresh citation. Other cases check recording breaks, metadata redaction, changes to permissions and bounded history scans. The scripted responses test the integration. They cannot measure whether a particular model selects the right tools.

## Runtime capabilities

The host checks the adapter’s declarations before sending a question or presenting a consent prompt. It rejects unsupported settings and prevents unsupported live input from entering the queue. The yoagent command runs seven additional tests covering visual permissions, cancellation, live input and opt-in personalization.

| Capability | yoagent | Rig test adapter |
| --- | --- | --- |
| Text, scoped tools, local compaction, cancellation | Supported | Supported |
| Live steering and follow-up | Supported | Rejected |
| Visual tools and manual attachments | Supported | Rejected |
| Confirmed memory and profile preferences | Supported | Rejected |
| Model summaries and reasoning options | Supported | Rejected |

## Optional external comparison

An external run sends generated questions and synthetic tool results to the explicitly selected provider. This can incur API charges. Keep credentials out of the checkout. Set `LIFEOS_BASE_URL`, `LIFEOS_MODEL` and, if needed, `LIFEOS_API_KEY` in the test process environment. Use a trusted HTTPS service or loopback endpoint supporting OpenAI Chat Completions with SSE and tools. The extra mode is disabled in CI.

```sh
python3 qa/check-rig.py --runtime rig --external quick
python3 qa/check-rig.py --runtime yoagent --external quick
python3 qa/check-rig.py --runtime rig --external evaluate
python3 qa/check-rig.py --runtime yoagent --external evaluate
```

Each command requests a separate run. Quick uses eight generated questions. Evaluate uses the 200-case inventory with both adapters in text-only mode. The 30 visual cases are marked unsupported. Read the numeric reports in the current directory, named `LifeOS-<runtime>-<mode>.json`. Running a command successfully does not imply a perfect model score. The script refuses to overwrite existing results. The optional tests receive the explicitly configured endpoint and use temporary synthetic archives. They do not read desktop history or saved model settings.

## Scope of this proof

The Rig adapter keeps whole pairs within a conservative byte allowance and preserves separate user supplements. Rig streams response events internally. The adapter publishes tool progress and the final answer only. No desktop runtime switch is installed. A production swap would still require equivalent image consent, long-lived session behavior, interactive updates and Windows performance testing.

---

LifeOS 1.2.0 · Copyright © 2026 Cigarliu and LifeOS contributors.
