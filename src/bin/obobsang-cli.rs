#[cfg(feature = "server")]
mod server;
#[cfg(target_os = "linux")]
mod updates;
use obobsang::Store;
use obobsang::{backup, repository};
use serde::Serialize;
use std::io::{self, BufRead, IsTerminal, Read};
use std::{env, path::Path, process::ExitCode};
use zeroize::{Zeroize, Zeroizing};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DavInput {
    endpoint: String,
    directory: String,
    username: String,
    password: String,
    #[serde(default)]
    key: String,
}

impl Drop for DavInput {
    fn drop(&mut self) {
        self.endpoint.zeroize();
        self.directory.zeroize();
        self.username.zeroize();
        self.password.zeroize();
        self.key.zeroize();
    }
}

fn webdav() -> Result<(repository::webdav::Remote, DavInput), Box<dyn std::error::Error>> {
    let data: DavInput = serde_json::from_str(&secret()?)
        .map_err(|_| "请从标准输入提供一行有效的 WebDAV 配置 JSON")?;
    let remote = repository::webdav::Remote::new(
        &data.endpoint,
        &data.directory,
        &data.username,
        &data.password,
    )?;
    Ok((remote, data))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct S3Input {
    endpoint: String,
    region: String,
    bucket: String,
    path_style: bool,
    access_key: String,
    secret_key: String,
    session_token: Option<String>,
    #[serde(default)]
    key: String,
}

impl Drop for S3Input {
    fn drop(&mut self) {
        self.endpoint.zeroize();
        self.access_key.zeroize();
        self.secret_key.zeroize();
        self.session_token.zeroize();
        self.key.zeroize();
    }
}

fn s3() -> Result<(repository::s3::Remote, S3Input), Box<dyn std::error::Error>> {
    let data: S3Input =
        serde_json::from_str(&secret()?).map_err(|_| "请从标准输入提供一行有效的 S3 配置 JSON")?;
    let remote = repository::s3::Remote::new(
        &data.endpoint,
        &data.region,
        &data.bucket,
        data.path_style,
        &data.access_key,
        &data.secret_key,
        data.session_token.as_deref(),
    )?;
    Ok((remote, data))
}

fn secret() -> Result<Zeroizing<String>, Box<dyn std::error::Error>> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Err("请通过标准输入管道传入口令或令牌，避免在终端回显".into());
    }
    let mut secret = Zeroizing::new(String::new());
    if stdin.lock().take(8193).read_line(&mut secret)? > 8192 {
        return Err("输入过长".into());
    }
    while secret.ends_with(['\r', '\n']) {
        secret.pop();
    }
    Ok(secret)
}

#[cfg(target_os = "linux")]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MergeInput {
    key: String,
    token: String,
    choices: Vec<repository::merge::Choice>,
}

#[cfg(target_os = "linux")]
fn merge_input() -> Result<MergeInput, Box<dyn std::error::Error>> {
    const MAX: u64 = 16 << 20;
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Err("请通过标准输入管道提供合并选择".into());
    }
    let mut raw = Zeroizing::new(Vec::new());
    stdin.lock().take(MAX + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX {
        return Err("合并选择超过 16 MiB".into());
    }
    let mut input: MergeInput =
        serde_json::from_slice(&raw).map_err(|_| "请输入有效的合并选择 JSON")?;
    if input.key.len() > 8192 || input.token.len() != 64 || input.choices.len() > 60_000 {
        input.key.zeroize();
        return Err("合并选择无效".into());
    }
    Ok(input)
}

fn print_json(value: impl Serialize) -> Result<(), Box<dyn std::error::Error>> {
    println!("{}", serde_json::to_string(&value)?);
    Ok(())
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        #[cfg(feature = "server")]
        [cmd, db, port] if cmd == "serve" || cmd == "serve-write" => {
            return server::serve(
                Path::new(db),
                port.to_str().ok_or("无效端口")?.parse()?,
                secret()?,
                cmd == "serve-write",
            );
        }
        [cmd] if cmd == "write-routes" => return print_json(obobsang::api::write::ROUTES),
        [cmd, db, endpoint] if cmd == "write" => {
            let path = endpoint.to_str().ok_or("无效接口")?;
            if !obobsang::api::write::ROUTES.contains(&path) {
                return Err("不支持此写入接口".into());
            }
            let mut data = Vec::new();
            io::stdin().lock().take(65537).read_to_end(&mut data)?;
            let body = obobsang::api::write::parse_body(&data)?;
            return print_json(Store::open_writer(db)?.write_api(path, &body));
        }
        [cmd, db] if cmd == "mcp" => {
            obobsang::mcp::serve(
                &Store::read_only(db)?,
                io::stdin().lock(),
                io::stdout().lock(),
            )?;
            return Ok(());
        }
        [cmd, db, endpoint] if cmd == "query" => {
            let mut data = Vec::new();
            io::stdin().lock().take(65537).read_to_end(&mut data)?;
            if data.len() > 65536 {
                return Err("请求体不能超过 64 KiB".into());
            }
            let body = if data.is_empty() {
                serde_json::json!({})
            } else {
                serde_json::from_slice(&data)?
            };
            if !body.is_object() {
                return Err("请输入 JSON 对象".into());
            }
            return print_json(
                Store::read_only(db)?.api(endpoint.to_str().ok_or("无效接口")?, &body),
            );
        }
        #[cfg(target_os = "linux")]
        [cmd, source, target, extra @ ..] if cmd == "notebook-decrypt" && extra.len() <= 1 => {
            return print_json(obobsang::encrypted_notebook::decrypt(
                Path::new(source),
                Path::new(target),
                &secret()?,
                extra.first().map(Path::new),
            )?);
        }
        #[cfg(target_os = "linux")]
        [cmd, source, target] if cmd == "notebook-encrypt" => {
            return print_json(obobsang::encrypted_notebook::encrypt(
                Path::new(source),
                Path::new(target),
                &secret()?,
            )?);
        }
        #[cfg(target_os = "linux")]
        [cmd, provider, profile, space, book, anchor]
            if cmd == "repo-updates" || cmd == "repo-updates-write" =>
        {
            return updates::run(
                provider,
                Path::new(profile),
                space,
                book,
                Path::new(anchor),
                cmd == "repo-updates-write",
            );
        }
        [cmd] if cmd == "s3-head" => {
            let (remote, _) = s3()?;
            return print_json(remote.head()?);
        }
        [cmd, destination] if cmd == "s3-pull" => {
            let (remote, settings) = s3()?;
            return print_json(remote.pull(Path::new(destination), &settings.key)?);
        }
        [cmd, repo, token] if cmd == "s3-push" => {
            let (remote, settings) = s3()?;
            return print_json(remote.push(
                Path::new(repo),
                &settings.key,
                token.to_str().ok_or("无效的远端版本")?,
            )?);
        }
        [cmd] if cmd == "webdav-head" => {
            let (remote, _) = webdav()?;
            return print_json(remote.head()?);
        }
        [cmd, destination] if cmd == "webdav-pull" => {
            let (remote, settings) = webdav()?;
            return print_json(remote.pull(Path::new(destination), &settings.key)?);
        }
        [cmd, repo, token] if cmd == "webdav-push" => {
            let (remote, settings) = webdav()?;
            return print_json(remote.push(
                Path::new(repo),
                &settings.key,
                token.to_str().ok_or("无效的远端版本")?,
            )?);
        }
        #[cfg(target_os = "linux")]
        [cmd, base, local, cloud] if cmd == "repo-merge-preview" => {
            return print_json(repository::merge::preview(
                Path::new(base),
                Path::new(local),
                Path::new(cloud),
                &secret()?,
            )?);
        }
        #[cfg(target_os = "linux")]
        [cmd, base, local, cloud, output] if cmd == "repo-merge" => {
            let input = merge_input()?;
            return print_json(repository::merge::apply(
                Path::new(base),
                Path::new(local),
                Path::new(cloud),
                Path::new(output),
                &Zeroizing::new(input.key),
                &input.token,
                input.choices,
            )?);
        }
        [cmd, repo] if cmd == "repo-list" => {
            return print_json(repository::list(Path::new(repo), &secret()?)?);
        }
        [cmd, repo, target, id] if cmd == "repo-restore" => {
            return print_json(repository::restore_at(
                Path::new(repo),
                Path::new(target),
                &secret()?,
                id.to_str().ok_or("无效快照 ID")?,
            )?);
        }
        [cmd, data, target, previous] if cmd == "repo-create" => {
            return print_json(repository::create_from(
                Path::new(data),
                Path::new(target),
                &secret()?,
                Path::new(previous),
            )?);
        }
        [cmd, source, target] if cmd == "repo-create" || cmd == "repo-restore" => {
            let op = if cmd == "repo-create" {
                repository::create
            } else {
                repository::restore
            };
            return print_json(op(Path::new(source), Path::new(target), &secret()?)?);
        }
        [cmd, file] if cmd == "check" => backup::check_file(Path::new(file))?,
        [cmd, source, target] if cmd == "backup" || cmd == "restore" => {
            backup::copy_from(Path::new(source), Path::new(target))?
        }
        _ => {
            return Err(
                "用法 obobsang-cli check 数据库 | backup 数据库 新文件 | restore 备份 新数据库 | notebook-decrypt 笔记本目录 新数据目录 [密钥备份]（Linux） | notebook-encrypt 单本数据目录 新数据目录（Linux） | s3-head | s3-pull 新仓库 | s3-push 仓库 远端版本 | webdav-head | webdav-pull 新仓库 | webdav-push 仓库 远端版本 | repo-create 数据目录 新仓库 [旧仓库] | repo-updates[-write] 服务 配置目录 空间ID 本地笔记本编号 加密基线 | repo-merge-preview 基线 本地 远端 | repo-merge 基线 本地 远端 新仓库 | repo-list 仓库 | repo-restore 仓库 新数据目录 [快照ID] | mcp 数据库 | query 数据库 接口 | write-routes | write 数据库 接口 | serve 数据库 端口（只读，需 server 功能） | serve-write 数据库 端口（读写，需 server 功能）"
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
