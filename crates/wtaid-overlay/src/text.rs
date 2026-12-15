//! Background reader for text indicators.
//!
//! One thread, one model: it captures the search area, finds the label anchor,
//! segments the digits and recognises each box with the local model. The UI
//! thread only receives accepted values, so a slow or hung capture cannot
//! freeze the HUD.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use wtaid_glyphs::{Anchor, CounterTracker, Decoded, Tracked};
use wtaid_hud::TextItem;
use wtaid_neural::NeuralOcr;

/// Minimum label correlation for a frame to be used.
const MIN_LABEL_SCORE: f32 = 0.45;
/// Delay between passes.
const INTERVAL: Duration = Duration::from_millis(400);

pub struct Worker {
    values: std::sync::mpsc::Receiver<(usize, String)>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn spawn(items: Arc<Mutex<Vec<TextItem>>>, active: Arc<AtomicBool>) -> Option<Self> {
        if !cfg!(windows) {
            return None;
        }
        let models = std::env::current_exe()
            .ok()?
            .parent()?
            .join("models")
            .join("text-recognition.onnx");
        let (sender, receiver) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let handle = std::thread::Builder::new()
            .name("wtaid-text".to_string())
            .spawn(move || {
                // Loading the ONNX model takes noticeable time; keep it off
                // the overlay's render thread.
                let Ok(engine) = NeuralOcr::load_recognition(&models, true) else {
                    return;
                };
                run(items, sender, engine, active, thread_stop);
            })
            .ok()?;
        Some(Self {
            values: receiver,
            stop,
            handle: Some(handle),
        })
    }

    /// Ask the worker to stop and release the model. The thread exits after its
    /// current sleep; it is detached rather than joined, so the UI never waits
    /// for a capture.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.handle.take();
    }

    /// Next accepted value, without allocating a temporary list.
    pub fn try_recv(&self) -> Option<(usize, String)> {
        self.values.try_recv().ok()
    }
}

fn run(
    items: Arc<Mutex<Vec<TextItem>>>,
    sender: Sender<(usize, String)>,
    engine: NeuralOcr,
    active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    let mut live: Option<wtaid_ocr::LiveCapture> = None;
    let mut trackers: Vec<CounterTracker> = Vec::new();
    let mut anchors: Vec<Option<Anchor>> = Vec::new();
    let mut last: Vec<TextItem> = Vec::new();
    let mut was_active = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let snapshot = items.lock().map(|items| items.clone()).unwrap_or_default();
        // A changed item means a new anchor, search area or scale: drop the
        // cached anchor and the tracker so a recalibration takes effect at once.
        if snapshot != last {
            trackers = (0..snapshot.len()).map(|_| CounterTracker::new()).collect();
            anchors = vec![None; snapshot.len()];
            last = snapshot.clone();
        }
        if !active.load(Ordering::Relaxed) {
            // Left the aircraft (hangar, loading): forget the counters so the
            // next sortie starts without the previous loadout's numbers. The
            // capture is skipped too, there is nothing to read in the hangar.
            if was_active {
                for tracker in &mut trackers {
                    *tracker = CounterTracker::new();
                }
                was_active = false;
            }
            // Keep no WGC session alive while parked in the hangar: the capture
            // would keep copying frames nobody reads.
            live = None;
            std::thread::sleep(INTERVAL);
            continue;
        }
        was_active = true;
        if !snapshot.iter().any(|item| item.visible) {
            live = None;
            std::thread::sleep(INTERVAL);
            continue;
        }
        // One persistent capture session per sortie, one frame per pass.
        // Opening a new WGC/D3D11 session for every pass slowly grows the
        // process. The session is started on the first active pass and dropped
        // when the aircraft is left.
        if live.as_ref().is_none_or(wtaid_ocr::LiveCapture::is_closed) {
            live = wtaid_ocr::LiveCapture::start(wtaid_game::GAME_WINDOW_TITLE).ok();
        }
        let Some(window) = live.as_ref().and_then(wtaid_ocr::LiveCapture::frame) else {
            std::thread::sleep(INTERVAL);
            continue;
        };
        for (index, item) in snapshot.iter().enumerate() {
            if !item.visible {
                continue;
            }
            if anchors[index].is_none() {
                anchors[index] = Anchor::load(&wtaid_config::anchor_path(&item.anchor)).ok();
            }
            let Some(anchor) = &anchors[index] else {
                continue;
            };
            let search = wtaid_glyphs::Rect {
                x: item.search[0],
                y: item.search[1],
                width: item.search[2],
                height: item.search[3],
            };
            let Some(frame) = window.crop(search.x, search.y, search.width, search.height) else {
                continue;
            };
            let hit = anchor.search(&frame.rgba, frame.width, frame.height);
            if hit.score < MIN_LABEL_SCORE {
                continue;
            }
            let rect = anchor.value_rect_at(hit.x, hit.y, hit.scale);
            let Some(crop) = frame.crop(rect.x, rect.y, rect.width, rect.height) else {
                continue;
            };
            let boxes: Vec<(u32, u32, u32, u32)> =
                wtaid_glyphs::boxes(&crop.rgba, crop.width, crop.height)
                    .into_iter()
                    .map(|box_| (box_.x, box_.y, box_.width, box_.height))
                    .collect();
            let Ok(text) =
                engine.read_boxes(&crop.rgba, crop.width, crop.height, item.scale, &boxes)
            else {
                continue;
            };
            let decoded = Decoded {
                value: text.parse().ok(),
                text,
                confidence: 1.0,
            };
            if let Tracked::Accepted { text, .. } = trackers[index].update(&decoded) {
                let _ = sender.send((index, text));
            }
        }
        std::thread::sleep(INTERVAL);
    }
}
