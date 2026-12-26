//! Offers releases of harmless scripts under the names of the real tools.

fn main() {
    let address = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1:8766".into());
    let fake = rustycast_downloads::fake::Fake::start(&address);
    println!("{}", fake.url());
    loop {
        std::thread::park();
    }
}
