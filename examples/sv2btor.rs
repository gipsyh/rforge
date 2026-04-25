use std::env;
use std::path::PathBuf;
use std::process;

fn main() {
    let args = env::args().collect::<Vec<_>>();
    if !(args.len() == 3 || args.len() == 4) {
        eprintln!("usage: sv2btor <top> <input.sv> [output.btor]");
        process::exit(2);
    }

    let top = &args[1];
    let input = PathBuf::from(&args[2]);
    let btor = match rforge::synthesize_file(&input, top) {
        Ok(btor) => btor,
        Err(err) => {
            eprintln!("{err}");
            process::exit(1);
        }
    };

    if let Some(output) = args.get(3) {
        btor.to_file(output);
    } else {
        print!("{btor}");
    }
}
