fn main() {
    println!("cargo:rerun-if-env-changed=OHOS_NDK_HOME");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("ohos") {
        napi_build_ohos::setup();
        println!("cargo:rustc-link-lib=dylib=ohfileuri");
    }
}
