use obobsang::{backup, repository};
use std::io::{self, BufRead, IsTerminal, Read};
use std::{env, path::Path, process::ExitCode};
use zeroize::Zeroizing;

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [cmd, source, target] if cmd == "repo-create" || cmd == "repo-restore" => {
            let stdin = io::stdin();
            if stdin.is_terminal() {
                return Err("请通过标准输入管道传入口令，避免在终端回显".into());
            }
            let mut secret = Zeroizing::new(String::new());
            if stdin.lock().take(8193).read_line(&mut secret)? > 8192 {
                return Err("口令过长".into());
            }
            let op = if cmd == "repo-create" {
                repository::create
            } else {
                repository::restore
            };
            let snapshot = op(
                Path::new(source),
                Path::new(target),
                secret.trim_end_matches(['\n', '\r']),
            )?;
            println!("{}", serde_json::to_string(&snapshot)?);
            return Ok(());
        }
        [cmd, file] if cmd == "check" => backup::check_file(Path::new(file))?,
        [cmd, source, target] if cmd == "backup" || cmd == "restore" => {
            backup::copy_from(Path::new(source), Path::new(target))?
        }
        _ => {
            return Err(
                "用法 obobsang-cli check 数据库 | backup 数据库 新文件 | restore 备份 新数据库 | repo-create 数据目录 新仓库 | repo-restore 仓库 新数据目录"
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
