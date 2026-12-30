use std::env;
use std::io;
use std::path::Path;

use chess_kit_bench::{register, verify};

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let baseline = match args.as_slice() {
        [command, directory, binary, revision, recipe] if command == "register" => {
            register(Path::new(directory), Path::new(binary), revision, recipe)?
        }
        [command, directory] if command == "verify" => verify(Path::new(directory))?,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "usage: baseline register DIRECTORY BINARY REVISION RECIPE | verify DIRECTORY",
            ));
        }
    };

    println!("{}", serde_json::to_string_pretty(&baseline)?);
    Ok(())
}
