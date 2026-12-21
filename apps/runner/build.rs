fn main() {
    let build_time = jiff::Timestamp::now();
    println!(
        "cargo:rustc-env=BUILD_TIME={}",
        build_time.strftime("%d%m%Y%H%M%S")
    );
}
