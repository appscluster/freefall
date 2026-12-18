fn main() {
    let args = match freefall_linux_app::parse_args(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = freefall_linux_app::run_app(args) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
