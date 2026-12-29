use super::*;
pub fn write(root: &Path, _hevc: bool, _ci: bool) -> io::Result<bool> {
    Ok(["A", "B", "C"]
        .iter()
        .all(|g| root.join(g).join("dual.png").exists()))
}
