fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=../src/lib/sensitive.ts");
        println!("cargo:rerun-if-changed=ocr.json");
        println!("cargo:rerun-if-changed=prepare-ocr.mjs");
        println!("cargo:rerun-if-changed=ocr-assets");
        println!("cargo:rerun-if-env-changed=CATHIDE_OCR_DIR");
        let status = std::process::Command::new("node").arg("prepare-ocr.mjs").status().expect("Node.js is required to prepare OCR assets");
        assert!(status.success(), "Could not prepare verified OCR assets. For offline builds set CATHIDE_OCR_DIR to the ocr-v1 folder.");
    }
    tauri_build::build()
}
