//! Optional, bounded local inference. Never queue stale vision requests behind
//! embedding jobs. Cancellation drops the child so a reply cannot cross turns.
use serde_json::{Value, json};
use std::process::Stdio;
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::Mutex,
};

static WORKER: Mutex<Option<(Child, tokio::time::Instant)>> = Mutex::const_new(None);

#[cfg(test)]
#[tokio::test]
#[ignore = "requires the local model pack and a labelled test capture"]
async fn local_model_pack_replay() {
    let path = std::env::var("GAMEMATE_REPLAY_FRAME").unwrap();
    let name = std::env::var("GAMEMATE_REPLAY_NAME").unwrap();
    for _ in 0..2 {
        let start = std::time::Instant::now();
        let read = boss(&path).await.expect("local OCR unavailable");
        assert!(read.contains(&name));
        eprintln!("OCR {:?}", start.elapsed());
    }
    let rows = vec![
        "我最近想剪一个游戏视频，学习宣传视频预算只有100，你有推荐的。".to_string(),
        "这黑夜骑兵难不难打？".to_string(),
        "怎么出发地点？".to_string(),
    ];
    let start = std::time::Instant::now();
    let scores = rank("短片", &rows).await.unwrap();
    eprintln!("BGE {:?} {:?}", start.elapsed(), scores);
    assert!(scores[0] > scores[1].max(scores[2]));
}

fn start() -> Option<Child> {
    let models = std::env::current_exe()
        .ok()?
        .parent()?
        .join("resources/local-models-v1");
    if !models.is_dir() {
        return None;
    }
    // Only enable the optional pack on a build configured with a trusted
    // absolute interpreter. Never search the current folder or the PATH.
    let python = std::path::Path::new(option_env!("GAMEMATE_LOCAL_PYTHON")?);
    if !python.is_absolute() || !python.is_file() {
        return None;
    }
    let mut cmd = Command::new(python);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000 | 0x0000_4000); // CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS
    cmd.args([
        "-I",
        "-S",
        "-B",
        "-u",
        "-c",
        include_str!("local_models.py"),
    ])
    .arg(&models)
    .current_dir(models)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true)
    .spawn()
    .ok()
}

async fn request(input: Value) -> Option<Value> {
    let mut slot = WORKER.try_lock().ok()?;
    // The first PBZ HUD call includes interpreter and ONNX startup. Allow for
    // that only on a cold worker, without prewarming or queueing another job.
    let timeout_ms = if slot.is_none() && input.get("pbz").is_some() {
        2000
    } else {
        1250
    };
    let mut process = match slot.take() {
        Some((child, _)) => child,
        None => start()?,
    };
    let mut bytes = serde_json::to_vec(&input).ok()?;
    bytes.push(b'\n');
    let mut output = String::new();
    let round = async {
        process.stdin.as_mut()?.write_all(&bytes).await.ok()?;
        BufReader::new(process.stdout.as_mut()?)
            .read_line(&mut output)
            .await
            .ok()?;
        serde_json::from_str::<Value>(&output).ok()
    };
    let reply = tokio::time::timeout(Duration::from_millis(timeout_ms), round)
        .await
        .ok()??;
    let stamp = tokio::time::Instant::now();
    *slot = Some((process, stamp));
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let mut parked = WORKER.lock().await;
        if parked.as_ref().is_some_and(|(_, t)| *t == stamp) {
            *parked = None;
        }
    });
    Some(reply)
}

pub(crate) async fn rank(query: &str, rows: &[String]) -> Option<Vec<f32>> {
    if rows.is_empty() || rows.len() > 24 {
        return None;
    }
    let texts: Vec<_> = std::iter::once(query)
        .chain(rows.iter().map(String::as_str))
        .collect();
    let scores: Vec<f32> = serde_json::from_value(request(json!({"texts":texts})).await?).ok()?;
    (scores.len() == rows.len() && scores.iter().all(|s| s.is_finite())).then_some(scores)
}

pub(crate) async fn pbz_hud(path: &str) -> Option<Vec<(String, u8)>> {
    let rows: Vec<(String, u8)> =
        serde_json::from_value(request(json!({"pbz":path})).await?).ok()?;
    ((1..=2).contains(&rows.len())
        && rows.iter().all(|(name, hp)| {
            (1..=100).contains(hp)
                && (3..=20).contains(&name.chars().count())
                && name
                    .chars()
                    .all(|c| matches!(c, '\u{4e00}'..='\u{9fff}' | '：' | '·'))
        }))
    .then_some(rows)
}

pub(crate) async fn boss(path: &str) -> Option<String> {
    let value = request(json!({"frame":path})).await?;
    let name = value.as_str()?;
    ((2..=26).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "·「」『』“”‘’（）・ ".contains(c))
        && name.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)))
    .then(|| name.to_owned())
}
