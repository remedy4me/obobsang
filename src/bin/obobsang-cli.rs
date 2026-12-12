use obobsang::backup;
use std::{env, path::Path, process::ExitCode};

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [cmd, file] if cmd == "check" => backup::check_file(Path::new(file))?,
        [cmd, source, target] if cmd == "backup" || cmd == "restore" => {
            backup::copy_from(Path::new(source), Path::new(target))?
        }
        _ => {
            return Err(
                "用法 obobsang-cli check 数据库 | backup 数据库 新文件 | restore 备份 新数据库"
                    .into(),
            );
        }
    }
    println!("完整性检查通过");
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
