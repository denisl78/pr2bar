//! The page must load: one syntax error in its script and the whole window stays empty.

use std::process::Command;

#[test]
fn the_page_script_parses() {
    let Ok(node) = which_node() else {
        eprintln!("node isn't installed: the page script wasn't checked");
        return;
    };
    let page = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/index.html")).unwrap();
    let script = &page[page.find("<script>").unwrap() + "<script>".len()..page.rfind("</script>").unwrap()];
    let file = std::env::temp_dir().join(format!("pr2bar-ui-page-{}.js", std::process::id()));
    std::fs::write(&file, script).unwrap();
    let out = Command::new(node).arg("--check").arg(&file).output().unwrap();
    let _ = std::fs::remove_file(&file);
    assert!(out.status.success(), "the page script doesn't parse:\n{}", String::from_utf8_lossy(&out.stderr));
}

fn which_node() -> Result<String, ()> {
    let found = Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success());
    if found {
        return Ok("node".into());
    }
    // Installed with nvm, so not on the PATH of every shell.
    let home = std::env::var("HOME").map_err(|_| ())?;
    let mut versions: Vec<_> = std::fs::read_dir(format!("{home}/.nvm/versions/node")).map_err(|_| ())?.flatten().map(|e| e.path().join("bin/node")).filter(|p| p.exists()).collect();
    versions.sort();
    versions.pop().map(|p| p.display().to_string()).ok_or(())
}
