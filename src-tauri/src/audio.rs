//! 出力デバイスごとの再生スレッド。cpal `Stream` はそのスレッドが所有する (Windows では !Send)。
//! 再生キュー / 音量 / 取り消し (skip・stop) / rubato による出力先レートへの変換。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, anyhow};
use audioadapter_buffers::direct::InterleavedSlice;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use rubato::{Fft, FixedSync, Resampler};
use serde::Serialize;

use crate::error::{AppError, Code, coded};
use crate::lock;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub is_virtual: bool,
    pub sample_rate: u32,
    pub is_default: bool,
}

pub fn list_devices() -> anyhow::Result<Vec<Device>> {
    let host = cpal::default_host();
    let default_id = host.default_output_device().and_then(|d| d.id().ok()).map(|i| i.to_string());
    Ok(host
        .output_devices()?
        .filter_map(|d| {
            let id = d.id().ok()?.to_string();
            let name = d.description().ok()?.name().to_owned();
            // ponytail: 名前の部分一致による判定。VB-Cable / VoiceMeeter 以外の仮想デバイスは漏れる。
            // 必要になったら WASAPI のエンドポイント情報 (フォームファクタ等) で判定する。
            let lower = name.to_lowercase();
            let is_virtual = ["cable", "voicemeeter", "virtual"].iter().any(|k| lower.contains(k));
            Some(Device {
                is_default: default_id.as_ref() == Some(&id),
                sample_rate: d.default_output_config().map(|c| c.sample_rate()).unwrap_or(0),
                id,
                name,
                is_virtual,
            })
        })
        .collect())
}

/// ボイチェンの既定出力: 名前に "CABLE Input" を含む仮想デバイス ("CABLE In 16ch" は除外される)
pub fn find_cable_input() -> Option<String> {
    list_devices().ok()?.into_iter().find(|d| d.is_virtual && d.name.contains("CABLE Input")).map(|d| d.id)
}

/// 再生する1文ぶんの音声 (mono f32)。
pub struct Clip {
    /// 0 なら状態を通知しない (test_tone)
    pub log_id: u64,
    pub pcm: Arc<Vec<f32>>,
    pub rate: u32,
    pub volume: f32,
    /// メッセージの最初 / 最後の文か (Started / Finished の通知に使う)
    pub first: bool,
    pub last: bool,
    /// 主出力だけが状態を通知する (モニター出力は通知しない)
    pub report: bool,
    pub cancel: Arc<AtomicBool>,
}

pub enum PlayEvent {
    Started(u64),
    Finished(u64),
    /// デバイス切断・変換失敗などで最後まで鳴らせなかった
    Failed(u64, AppError),
}

type OnEvent = Arc<dyn Fn(PlayEvent) + Send + Sync>;

enum Msg {
    Clip(Clip),
    Event(PlayEvent),
    Broken(String),
}

struct Seg {
    log_id: u64,
    pcm: Vec<f32>,
    pos: usize,
    first: bool,
    last: bool,
    cancel: Arc<AtomicBool>,
}

type Queue = Arc<Mutex<VecDeque<Seg>>>;

/// デバイスを開いて再生を始めるまでの上限 (ドライバが固まっても合成スレッドを止めない)
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

/// device id → (世代, 送信口)。世代は終了したスレッドが自分のエントリだけを外すための目印
type PlayerMap = Arc<Mutex<HashMap<String, (u64, Sender<Msg>)>>>;

static NEXT_GEN: AtomicU64 = AtomicU64::new(1);

/// device id ("" = 既定デバイス) → 再生スレッド
pub struct Players {
    map: PlayerMap,
    on_event: OnEvent,
}

impl Players {
    pub fn new(on_event: impl Fn(PlayEvent) + Send + Sync + 'static) -> Self {
        Self { map: Arc::default(), on_event: Arc::new(on_event) }
    }

    pub fn play(&self, device_id: &str, clip: Clip) -> anyhow::Result<()> {
        let mut msg = Msg::Clip(clip);
        {
            let mut map = lock(&self.map);
            if let Some((_, tx)) = map.get(device_id) {
                match tx.send(msg) {
                    Ok(()) => return Ok(()),
                    // スレッドが panic などで消えていれば作り直す (正常終了時は自分で map から外れる)
                    Err(mpsc::SendError(m)) => {
                        msg = m;
                        map.remove(device_id);
                    }
                }
            }
        }
        // デバイスを開くのは時間がかかりうるので map の lock の外で
        let (generation, tx) = spawn_player(device_id.to_owned(), self.on_event.clone(), self.map.clone())?;
        let mut map = lock(&self.map);
        let (g, target) = map.entry(device_id.to_owned()).or_insert_with(|| (generation, tx.clone()));
        if *g != generation {
            // 並行して別スレッドが先に作った。こちらは閉じる
            let _ = tx.send(Msg::Broken("superseded".into()));
        }
        target.send(msg).map_err(|_| coded(Code::OutputStopped, format!("audio thread for {device_id:?} stopped")).into())
    }
}

fn open_device(id: &str) -> anyhow::Result<cpal::Device> {
    let host = cpal::default_host();
    if id.is_empty() {
        return host.default_output_device().context("no default output device");
    }
    let id = id.parse::<cpal::DeviceId>().map_err(|e| coded(Code::DeviceNotFound, format!("bad device id {id}: {e:?}")))?;
    host.device_by_id(&id).ok_or_else(|| coded(Code::DeviceNotFound, format!("device not found: {id}")).into())
}

fn spawn_player(device_id: String, on_event: OnEvent, map: PlayerMap) -> anyhow::Result<(u64, Sender<Msg>)> {
    let (tx, rx) = mpsc::channel::<Msg>();
    let (ready_tx, ready_rx) = mpsc::channel::<anyhow::Result<()>>();
    let cb_tx = tx.clone();
    let generation = NEXT_GEN.fetch_add(1, Ordering::Relaxed);
    std::thread::Builder::new().name(format!("audio {device_id}")).spawn(move || {
        let queue: Queue = Arc::default();
        let (stream, rate) = match open_stream(&device_id, queue.clone(), cb_tx) {
            Ok(v) => v,
            Err(e) => return drop(ready_tx.send(Err(e))),
        };
        if ready_tx.send(Ok(())).is_err() {
            return; // 呼び出し側がタイムアウトで諦めた
        }
        let fail = |id: u64, why: AppError| {
            if id != 0 {
                on_event(PlayEvent::Failed(id, why));
            }
        };
        // ponytail: 待機中も無音を流し続ける (デバイスを掴みっぱなし)。気になれば idle で pause する。
        let reason = loop {
            let Ok(msg) = rx.recv() else { break "channel closed".to_owned() };
            match msg {
                Msg::Clip(c) => match resample(&c.pcm, c.rate, rate) {
                    Ok(mut pcm) => {
                        pcm.iter_mut().for_each(|s| *s = (*s * c.volume).clamp(-1.0, 1.0));
                        let log_id = if c.report { c.log_id } else { 0 };
                        lock(&queue).push_back(Seg { log_id, pcm, pos: 0, first: c.first, last: c.last, cancel: c.cancel });
                    }
                    Err(e) if c.report => fail(c.log_id, format!("resample: {e:#}").into()),
                    Err(e) => eprintln!("[{device_id}] monitor resample: {e:#}"),
                },
                Msg::Event(e) => on_event(e),
                Msg::Broken(e) => break e,
            }
        };
        eprintln!("[{device_id}] audio thread exit: {reason}");
        // 先に map から外す (play は map の lock 下で send するので、以後この rx に届くものは無い)
        {
            let mut m = lock(&map);
            if m.get(&device_id).is_some_and(|(g, _)| *g == generation) {
                m.remove(&device_id);
            }
        }
        drop(stream);
        // 鳴らせなかった項目を error にする (LogItem が queued/playing のまま残らないように)
        let why = AppError::from(coded(Code::OutputStopped, format!("output stopped: {reason}")));
        let mut failed = HashSet::new();
        let mut fail_once = |id: u64| {
            if failed.insert(id) {
                fail(id, why.clone());
            }
        };
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Clip(c) if c.report => fail_once(c.log_id),
                Msg::Event(e) => on_event(e),
                _ => {}
            }
        }
        for seg in lock(&queue).drain(..) {
            if !seg.cancel.load(Ordering::Relaxed) {
                fail_once(seg.log_id);
            }
        }
    })?;
    match ready_rx.recv_timeout(OPEN_TIMEOUT) {
        Ok(r) => r.map(|()| (generation, tx)),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(coded(Code::DeviceTimeout, "opening output device timed out").into()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(coded(Code::OutputStopped, "audio thread died").into()),
    }
}

fn open_stream(device_id: &str, queue: Queue, tx: Sender<Msg>) -> anyhow::Result<(cpal::Stream, u32)> {
    use cpal::SampleFormat as F;
    let dev = open_device(device_id)?;
    let sup = dev.default_output_config()?;
    let rate = sup.sample_rate();
    let config: cpal::StreamConfig = sup.config();
    let stream = match sup.sample_format() {
        F::F32 => build::<f32>(&dev, config, queue, tx),
        F::F64 => build::<f64>(&dev, config, queue, tx),
        F::I16 => build::<i16>(&dev, config, queue, tx),
        F::I32 => build::<i32>(&dev, config, queue, tx),
        F::U16 => build::<u16>(&dev, config, queue, tx),
        F::U8 => build::<u8>(&dev, config, queue, tx),
        F::I8 => build::<i8>(&dev, config, queue, tx),
        F::U32 => build::<u32>(&dev, config, queue, tx),
        f => return Err(anyhow!("unsupported sample format {f:?}")),
    }?;
    stream.play()?;
    Ok((stream, rate))
}

fn build<T: SizedSample + FromSample<f32>>(
    dev: &cpal::Device,
    config: cpal::StreamConfig,
    queue: Queue,
    tx: Sender<Msg>,
) -> anyhow::Result<cpal::Stream> {
    let chans = config.channels as usize;
    let err_tx = tx.clone();
    Ok(dev.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut q = lock(&queue);
            for frame in data.chunks_mut(chans) {
                frame.fill(T::from_sample(next_sample(&mut q, &tx)));
            }
        },
        move |e| drop(err_tx.send(Msg::Broken(e.to_string()))),
        None,
    )?)
}

fn next_sample(q: &mut VecDeque<Seg>, tx: &Sender<Msg>) -> f32 {
    loop {
        let Some(seg) = q.front_mut() else { return 0.0 };
        let cancelled = seg.cancel.load(Ordering::Relaxed);
        if cancelled || seg.pos >= seg.pcm.len() {
            if !cancelled && seg.last && seg.log_id != 0 {
                let _ = tx.send(Msg::Event(PlayEvent::Finished(seg.log_id)));
            }
            q.pop_front();
            continue;
        }
        if seg.pos == 0 && seg.first && seg.log_id != 0 {
            let _ = tx.send(Msg::Event(PlayEvent::Started(seg.log_id)));
        }
        seg.pos += 1;
        return seg.pcm[seg.pos - 1];
    }
}

fn resample(src: &[f32], from: u32, to: u32) -> anyhow::Result<Vec<f32>> {
    if from == to || src.is_empty() {
        return Ok(src.to_vec());
    }
    let mut r = Fft::<f32>::new(from as usize, to as usize, 1024, 1, FixedSync::Input)?;
    let input = InterleavedSlice::new(src, 1, src.len())?;
    Ok(r.process_all(&input, src.len(), None)?.take_data())
}

/// 440Hz 0.5 秒 (音量 0.3)
pub fn tone() -> Clip {
    let rate = 48_000;
    let pcm = (0..rate / 2).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin()).collect();
    Clip {
        log_id: 0,
        pcm: Arc::new(pcm),
        rate,
        volume: 0.3,
        first: true,
        last: true,
        report: false,
        cancel: Arc::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::resample;

    #[test]
    fn resample_length() {
        let src = vec![0.1f32; 24_000];
        let out = resample(&src, 24_000, 48_000).unwrap();
        assert!((out.len() as i64 - 48_000).abs() <= 2, "len {}", out.len());
        assert_eq!(resample(&src, 48_000, 48_000).unwrap().len(), 24_000);
        assert!(resample(&[], 24_000, 44_100).unwrap().is_empty());
    }
}
