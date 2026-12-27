use crate::{
    errors::CliError,
    output::{self, OutputFormat},
};
use reqwest::{Client, Method};
use serde::Serialize;
use serde_json::Value;
use std::{path::PathBuf, process::Stdio};
use tokio::{fs, process::Command};

fn bridge_token() -> Result<String, CliError> {
    if let Ok(token) = std::env::var("SUNO_WINDOWS_BRIDGE_TOKEN") {
        if !token.trim().is_empty() {
            return Ok(token.trim().to_string());
        }
    }
    #[cfg(windows)]
    {
        let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| {
            CliError::Config("LOCALAPPDATA is unavailable; set SUNO_WINDOWS_BRIDGE_TOKEN".into())
        })?;
        let path = PathBuf::from(local)
            .join("SunoTools")
            .join("bridge-token.txt");
        let token = std::fs::read_to_string(&path).map_err(|e| {
            CliError::Config(format!(
                "cannot read Windows bridge token at {}: {e}",
                path.display()
            ))
        })?;
        let token = token.trim().to_string();
        if token.is_empty() {
            return Err(CliError::Config(
                "Windows bridge token file is empty".into(),
            ));
        }
        Ok(token)
    }
    #[cfg(not(windows))]
    {
        Err(CliError::Config(
            "set SUNO_WINDOWS_BRIDGE_TOKEN to the Windows recording bridge token".into(),
        ))
    }
}

fn bridge() -> Result<(Client, String, String), CliError> {
    let base = std::env::var("SUNO_WINDOWS_BRIDGE_URL")
        .unwrap_or_else(|_| "http://100.105.204.108:18743".to_string());
    let token = bridge_token()?;
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(360))
        .build()
        .map_err(|e| CliError::Config(format!("cannot initialize bridge HTTP client: {e}")))?;
    Ok((client, format!("{}/", base.trim_end_matches('/')), token))
}

fn auth(req: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    req.bearer_auth(token)
}

async fn checked(req: reqwest::RequestBuilder) -> Result<reqwest::Response, CliError> {
    let response = req
        .send()
        .await
        .map_err(|e| CliError::Config(format!("Windows recording bridge unavailable: {e}")))?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(CliError::Config(format!(
            "Windows bridge returned {status}: {body}"
        )));
    }
    Ok(response)
}

async fn get_json(path: &str) -> Result<Value, CliError> {
    let (client, base, token) = bridge()?;
    let response = checked(auth(client.get(format!("{base}{path}")), &token)).await?;
    response
        .json()
        .await
        .map_err(|e| CliError::Config(format!("invalid bridge JSON: {e}")))
}

async fn post_json<T: Serialize>(path: &str, body: &T) -> Result<Value, CliError> {
    let (client, base, token) = bridge()?;
    let response = checked(auth(
        client.post(format!("{base}{path}")).json(body),
        &token,
    ))
    .await?;
    response
        .json()
        .await
        .map_err(|e| CliError::Config(format!("invalid bridge JSON: {e}")))
}

fn emit(value: &Value, fmt: OutputFormat) {
    match fmt {
        OutputFormat::Json => output::json::success(value),
        OutputFormat::Table => println!(
            "{}",
            serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
        ),
    }
}

pub async fn play_record(
    file: &str,
    seconds: u32,
    output: Option<&str>,
    import: bool,
    fmt: OutputFormat,
) -> Result<(), CliError> {
    if !(1..=3600).contains(&seconds) {
        return Err(CliError::InvalidInput(
            "seconds must be between 1 and 3600".into(),
        ));
    }
    let value = post_json(
        "play-record",
        &serde_json::json!({"file": file, "seconds": seconds}),
    )
    .await?;
    if let Some(output) = output {
        let job_id = value
            .get("job_id")
            .and_then(Value::as_str)
            .ok_or_else(|| CliError::Config("Windows bridge did not return job_id".into()))?;
        let deadline =
            tokio::time::Instant::now() + std::time::Duration::from_secs(seconds as u64 + 45);
        loop {
            let status = get_json(&format!("job?job_id={job_id}")).await?;
            match status
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
            {
                "complete" => return record_export(job_id, output, import, fmt).await,
                "failed" | "partial" => {
                    return Err(CliError::Config(format!(
                        "Windows recording did not complete: {status}"
                    )));
                }
                _ if tokio::time::Instant::now() >= deadline => {
                    return Err(CliError::Config(format!(
                        "timed out waiting for Windows recording job {job_id}: {status}"
                    )));
                }
                _ => tokio::time::sleep(std::time::Duration::from_secs(2)).await,
            }
        }
    }
    emit(&value, fmt);
    Ok(())
}

pub async fn record_start(
    playback_pid: u32,
    seconds: u32,
    fmt: OutputFormat,
) -> Result<(), CliError> {
    if !(1..=3600).contains(&seconds) {
        return Err(CliError::InvalidInput(
            "seconds must be between 1 and 3600".into(),
        ));
    }
    let value = post_json(
        "record/start",
        &serde_json::json!({"playback_pid": playback_pid, "seconds": seconds}),
    )
    .await?;
    emit(&value, fmt);
    Ok(())
}

pub async fn record_status(job_id: &str, fmt: OutputFormat) -> Result<(), CliError> {
    if job_id.is_empty() || !job_id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(CliError::InvalidInput("job_id must be alphanumeric".into()));
    }
    let value = get_json(&format!("job?job_id={job_id}")).await?;
    emit(&value, fmt);
    Ok(())
}

pub async fn record_list(fmt: OutputFormat) -> Result<(), CliError> {
    let value = get_json("jobs").await?;
    emit(&value, fmt);
    Ok(())
}

pub async fn record_export(
    job_id: &str,
    output: &str,
    import: bool,
    fmt: OutputFormat,
) -> Result<(), CliError> {
    if job_id.is_empty() || !job_id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(CliError::InvalidInput("job_id must be alphanumeric".into()));
    }
    let out = PathBuf::from(output);
    if out
        .extension()
        .and_then(|x| x.to_str())
        .map(|x| x.eq_ignore_ascii_case("mp3"))
        != Some(true)
    {
        return Err(CliError::InvalidInput(
            "output must have an .mp3 extension".into(),
        ));
    }
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .await
            .map_err(|e| CliError::InvalidInput(format!("cannot create output directory: {e}")))?;
    }
    let (client, base, token) = bridge()?;
    if out.exists() {
        return Err(CliError::InvalidInput(format!(
            "output already exists: {}",
            out.display()
        )));
    }
    let wav_response = checked(auth(
        client.get(format!("{base}file?job_id={job_id}")),
        &token,
    ))
    .await?;
    let wav = wav_response
        .bytes()
        .await
        .map_err(|e| CliError::Config(format!("cannot download WAV: {e}")))?;
    let wav_path = out.with_extension("bridge-tmp.wav");
    fs::write(&wav_path, &wav)
        .await
        .map_err(|e| CliError::InvalidInput(format!("cannot write temporary WAV: {e}")))?;
    let ffmpeg_result = Command::new("ffmpeg")
        .arg("-i")
        .arg(&wav_path)
        .arg("-codec:a")
        .arg("libmp3lame")
        .arg("-q:a")
        .arg("2")
        .arg(&out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .await;
    let _ = fs::remove_file(&wav_path).await;
    let ffmpeg = ffmpeg_result.map_err(|e| CliError::Config(format!("ffmpeg unavailable: {e}")))?;
    if !ffmpeg.status.success() {
        return Err(CliError::Config(format!(
            "ffmpeg MP3 encoding failed: {}",
            String::from_utf8_lossy(&ffmpeg.stderr)
        )));
    }
    let metadata = fs::metadata(&out)
        .await
        .map_err(|e| CliError::InvalidInput(format!("cannot inspect MP3 output: {e}")))?;
    if metadata.len() == 0 {
        return Err(CliError::Config("ffmpeg produced an empty MP3".into()));
    }
    let mut result = serde_json::json!({"job_id":job_id,"output":out.display().to_string(),"bytes":metadata.len(),"wav_bytes":wav.len(),"imported":false});
    if import {
        let name = out
            .file_name()
            .and_then(|x| x.to_str())
            .ok_or_else(|| CliError::InvalidInput("invalid output filename".into()))?;
        let mut url = reqwest::Url::parse(&format!("{base}import"))
            .map_err(|e| CliError::Config(format!("invalid bridge URL: {e}")))?;
        url.query_pairs_mut().append_pair("name", name);
        let mp3 = fs::read(&out)
            .await
            .map_err(|e| CliError::InvalidInput(format!("cannot read MP3 for import: {e}")))?;
        let response = checked(auth(client.request(Method::POST, url).body(mp3), &token)).await?;
        let imported: Value = response
            .json()
            .await
            .map_err(|e| CliError::Config(format!("invalid import response: {e}")))?;
        result["imported"] = Value::Bool(true);
        result["windows"] = imported;
    }
    emit(&result, fmt);
    Ok(())
}
