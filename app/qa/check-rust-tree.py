"""Reject regressions to a mixed native product anywhere in the repository."""
from pathlib import Path
import re
import subprocess

root = Path(__file__).resolve().parents[2]
tracked = subprocess.check_output(["git", "ls-files", "-z"], cwd=root).decode().split("\0")
source = {".h", ".hh", ".hpp", ".hxx", ".c", ".cc", ".cpp", ".cxx", ".ixx", ".c++",
          ".h++", ".inl", ".ipp", ".tpp", ".m", ".mm", ".vcxproj", ".vcproj", ".pdb",
          ".obj", ".lib", ".dll", ".exe", ".a", ".o", ".so", ".dylib"}
# The coverage runner is only linked in the opt-in executable. Avoid
# reintroducing a hand-declared external symbol hidden from normal tests.
if re.search(r'extern\s+"C"\s*\{', (root / 'app/src/coverage.rs').read_text(encoding="utf8")):
    raise SystemExit("Import Rust coverage functions directly")
for entry in filter(None, tracked):
    path = root / entry
    if path.suffix.lower() in source or path.name.lower() == "cmakelists.txt":
        raise SystemExit(f"Unexpected native source or binary: {entry}")
    if path.name == "build.rs" and re.search(
        r"\b(?:cc|cxx|cxx_build|cmake|autocxx_build)\s*::|\.cpp\s*\(|#include\s*[<\"]",
        path.read_text(encoding="utf8"),
    ):
        raise SystemExit(f"Native compilation in {entry}")
print(f"Checked the tracked tree. {sum(p.endswith('.rs') for p in tracked)} Rust files.")
