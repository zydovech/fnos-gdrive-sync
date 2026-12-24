use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tracing::warn;

use crate::models::APP_NAME;
use crate::store::new_short_id;

pub const DEFAULT_OPENAPI_SOCKET: &str = "/var/run/trim_open_gateway_apiscope.socket";

/// Client for calling fnOS official Backend Open API over `/var/run/trim_open_gateway_apiscope.socket`.
/// Always reads `TRIM_API_TOKEN` from the current process environment (never persisted or exposed to UI).
#[derive(Clone, Debug)]
pub struct FnosOpenApiClient {
    socket_path: PathBuf,
    app_name: String,
}

impl FnosOpenApiClient {
    pub fn new(socket_path: Option<String>) -> Self {
        let p = socket_path
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_OPENAPI_SOCKET.to_string());
        Self {
            socket_path: PathBuf::from(p),
            app_name: APP_NAME.to_string(),
        }
    }

    /// Returns true if the fnOS Open API socket exists and `TRIM_API_TOKEN` is injected.
    pub fn is_available(&self) -> bool {
        self.socket_path.exists() && self.read_token().is_some()
    }

    fn read_token(&self) -> Option<String> {
        std::env::var("TRIM_API_TOKEN")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Queries currently authorized shared folders for this app (`trim.file.getSharedAccessibleFolders`).
    pub async fn get_shared_accessible_folders(&self) -> Result<Vec<String>> {
        let data = self
            .call("trim.file.getSharedAccessibleFolders", json!({}))
            .await?;

        #[derive(Deserialize)]
        struct FoldersResp {
            #[serde(default)]
            paths: Vec<String>,
        }
        let parsed: FoldersResp =
            serde_json::from_value(data).context("解析飞牛共享授权目录列表失败")?;
        Ok(parsed.paths)
    }

    /// Removes a shared authorized folder (`trim.file.delSharedAccessibleFolder`).
    pub async fn del_shared_accessible_folder(&self, path: &str) -> Result<bool> {
        let data = self
            .call(
                "trim.file.delSharedAccessibleFolder",
                json!({ "path": path }),
            )
            .await?;
        let suc = data.get("suc").and_then(|v| v.as_bool()).unwrap_or(true);
        Ok(suc)
    }

    /// Converts internal `/vol*` paths into human-readable semantic paths (`trim.file.convertPath`).
    pub async fn convert_paths(
        &self,
        paths: &[String],
        language: &str,
    ) -> HashMap<String, String> {
        let mut map = HashMap::new();
        if paths.is_empty() || !self.is_available() {
            return map;
        }
        let lang = if language.trim().is_empty() {
            "zh-CN"
        } else {
            language
        };

        let res = self
            .call(
                "trim.file.convertPath",
                json!({
                    "path": paths,
                    "language": lang
                }),
            )
            .await;

        match res {
            Ok(data) => {
                #[derive(Deserialize)]
                struct ConvertItem {
                    path: String,
                    #[serde(rename = "semanticPath", default)]
                    semantic_path: String,
                }
                #[derive(Deserialize)]
                struct ConvertResp {
                    #[serde(default)]
                    result: Vec<ConvertItem>,
                }
                if let Ok(parsed) = serde_json::from_value::<ConvertResp>(data) {
                    for item in parsed.result {
                        if !item.semantic_path.is_empty() {
                            map.insert(item.path, item.semantic_path);
                        }
                    }
                }
            }
            Err(err) => {
                warn!(%err, "trim.file.convertPath failed (falling back to raw paths)");
            }
        }
        map
    }

    async fn call(&self, req_name: &str, data: Value) -> Result<Value> {
        let token = self
            .read_token()
            .ok_or_else(|| anyhow!("未检测到飞牛 TRIM_API_TOKEN 环境变量"))?;
        if !self.socket_path.exists() {
            bail!(
                "飞牛开放 API 套接字不存在（{}），当前可能运行在非飞牛环境或系统版本低于 1.2.0401",
                self.socket_path.display()
            );
        }

        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Envelope<'a> {
            req_id: String,
            req: &'a str,
            app_name: &'a str,
            data: Value,
        }

        let payload = serde_json::to_vec(&Envelope {
            req_id: new_short_id(),
            req: req_name,
            app_name: &self.app_name,
            data,
        })?;

        let raw_resp = tokio::time::timeout(
            Duration::from_secs(10),
            post_unix_http(&self.socket_path, "/api/v1/trimapp", &token, &payload),
        )
        .await
        .map_err(|_| anyhow!("调用飞牛开放 API ({req_name}) 超时"))??;

        #[derive(Deserialize)]
        struct ApiResp {
            #[serde(default)]
            code: i64,
            #[serde(default)]
            msg: String,
            #[serde(default)]
            data: Value,
        }

        let parsed: ApiResp = serde_json::from_slice(&raw_resp)
            .with_context(|| format!("解析飞牛开放 API ({req_name}) 响应 JSON 失败"))?;

        if parsed.code != 0 {
            bail!(
                "飞牛开放 API ({req_name}) 返回错误 [code={}]: {}",
                parsed.code,
                parsed.msg
            );
        }
        Ok(parsed.data)
    }
}

async fn post_unix_http(
    socket_path: &Path,
    path: &str,
    bearer_token: &str,
    body: &[u8],
) -> Result<Vec<u8>> {
    let mut stream = UnixStream::connect(socket_path)
        .await
        .with_context(|| format!("连接飞牛开放 API 套接字失败: {}", socket_path.display()))?;

    let req = format!(
        "POST {path} HTTP/1.1\r\n\
         Host: localhost\r\n\
         Content-Type: application/json\r\n\
         Authorization: Bearer {bearer_token}\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );

    stream.write_all(req.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await?;

    let mut raw = Vec::with_capacity(4096);
    stream.read_to_end(&mut raw).await?;

    parse_http_response_body(&raw)
}

fn parse_http_response_body(raw: &[u8]) -> Result<Vec<u8>> {
    let sep = b"\r\n\r\n";
    let Some(pos) = raw.windows(sep.len()).position(|w| w == sep) else {
        bail!("飞牛开放 API 返回了无效的 HTTP 响应");
    };
    let head_str = String::from_utf8_lossy(&raw[..pos]);
    let mut lines = head_str.lines();
    let status_line = lines.next().unwrap_or("");
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let is_chunked = lines.any(|l| {
        let lower = l.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });

    let body_raw = &raw[pos + sep.len()..];
    let body = if is_chunked {
        decode_chunked(body_raw)?
    } else {
        body_raw.to_vec()
    };

    if !(200..300).contains(&status_code) {
        let preview = String::from_utf8_lossy(&body);
        bail!("飞牛开放 API HTTP 错误 {status_code}: {}", preview.trim());
    }

    Ok(body)
}

fn decode_chunked(input: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut cur = input;
    loop {
        let Some(crlf) = cur.windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_str = std::str::from_utf8(&cur[..crlf])
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16)
            .with_context(|| format!("无效的 chunk 长度: {size_str}"))?;
        cur = &cur[crlf + 2..];
        if size == 0 {
            break;
        }
        if cur.len() < size {
            bail!("chunked 响应体被截断");
        }
        out.extend_from_slice(&cur[..size]);
        cur = &cur[size..];
        if cur.starts_with(b"\r\n") {
            cur = &cur[2..];
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixListener;

    #[test]
    fn parses_chunked_and_plain_http_responses() {
        let plain = b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"code\":0}\n";
        assert_eq!(parse_http_response_body(plain).unwrap(), b"{\"code\":0}\n");

        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n{\"a\":\r\n2\r\n1}\r\n0\r\n\r\n";
        assert_eq!(parse_http_response_body(chunked).unwrap(), b"{\"a\":1}");
    }

    #[tokio::test]
    async fn mock_unix_socket_shared_folders_and_path_convert() {
        let sock = format!("/tmp/trim_api_test_{}.sock", new_short_id());
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();

        let server_task = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut conn, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = conn.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]);
                let resp_json = if req_text.contains("getSharedAccessibleFolders") {
                    r#"{"reqId":"1","code":0,"msg":"","data":{"paths":["/vol1/1000/Photos"]}}"#
                } else {
                    r#"{"reqId":"2","code":0,"msg":"","data":{"status":0,"result":[{"path":"/vol1/1000/Photos","semanticPath":"存储空间1/admin 的文件/Photos"}]}}"#
                };
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_json.len(),
                    resp_json
                );
                conn.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        unsafe {
            std::env::set_var("TRIM_API_TOKEN", "test_token_123");
        }
        let client = FnosOpenApiClient::new(Some(sock.clone()));
        assert!(client.is_available());

        let folders = client.get_shared_accessible_folders().await.unwrap();
        assert_eq!(folders, vec!["/vol1/1000/Photos".to_string()]);

        let converted = client.convert_paths(&folders, "zh-CN").await;
        assert_eq!(
            converted.get("/vol1/1000/Photos").map(String::as_str),
            Some("存储空间1/admin 的文件/Photos")
        );

        server_task.await.unwrap();
        let _ = std::fs::remove_file(&sock);
    }
}
