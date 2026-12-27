fn main() {
    if let Err(message) = hoek_wm::run(false) {
        eprintln!("hoek-wm: {message}");
        std::process::exit(1);
    }
}
