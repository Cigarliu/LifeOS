# qppocr-kernels 0.5.0

LifeOS uses this package under Apache-2.0. Source is the upstream crates.io archive with SHA256 25f934c3c2d8c3f1310c2cc39ac366ebdaea9f97b4e06345909ab0d7774ea270, commit 86e76a7836322539b8b1c98256cee29261d29d28 in qinwenhui/qppocr. Only the library is included. Example, test and workspace lint entries have been omitted from Cargo.toml.

Local change for 0.5.2 in src/buf.rs sets a transient free block budget and adds trim_free so the single OCR worker can return unneeded large allocations after detection or on cancellation. The CRT declarations also use c_void pointer types. Live tensors, operators and model weights are unchanged. Cargo uses this same local package for the core and the application. It is statically linked into the portable binary.

LifeOS 1.3.0 updates src/buf.rs to track the allocated capacity on each
owned block, bound the free pool to 12 MiB and release large allocations
directly through the operating system. Platform bindings use the existing
windows-sys and libc versions. src/conv.rs adds a worker-local release hook.
Model shutdown releases weights and thread scratch before draining unused
blocks. Inference math, image scale and model inputs remain unchanged.

The detector stem can scope a smaller per-block recycling limit to a
single call on its worker thread. This only affects newly released
page-backed buffers. Exit, cancellation and unwinding restore the prior
limit. The global free pool budget remains 12 MiB.
