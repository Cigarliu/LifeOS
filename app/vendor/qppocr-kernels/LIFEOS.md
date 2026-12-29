# qppocr-kernels 0.5.0

LifeOS uses this package under Apache-2.0. Source is the upstream crates.io archive with SHA256 25f934c3c2d8c3f1310c2cc39ac366ebdaea9f97b4e06345909ab0d7774ea270, commit 86e76a7836322539b8b1c98256cee29261d29d28 in qinwenhui/qppocr. Only the library is included. Example, test and workspace lint entries have been omitted from Cargo.toml.

Local change for 0.5.2 in src/buf.rs sets a transient free block budget and adds trim_free so the single OCR worker can return unneeded large allocations after detection or on cancellation. The CRT declarations also use c_void pointer types. Live tensors, operators and model weights are unchanged. Cargo uses this same local package for the core and the application. It is statically linked into the portable binary.
