//! Synthetic read-only producer. The host owns the database.
use std::io::{BufRead, Write};
fn main() {
    let input = std::io::stdin();
    for line in input.lock().lines().map_while(Result::ok) {
        match line.as_str() {
            "scan" => println!("v1:begin"),
            "a" | "b" => println!("v1:{line}"),
            "end" => println!("v1:end"),
            _ => println!("v2:unknown"),
        }
        std::io::stdout().flush().unwrap();
    }
}
