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

use wtaid_glyphs::{Anchor, AnchorHit, CounterTracker, Decoded, Tracked};
use wtaid_hud::TextItem;
use wtaid_neural::NeuralOcr;

/// Minimum label correlation for a frame to be used.
const MIN_LABEL_SCORE: f32 = 0.45;
/// Delay between passes.
const INTERVAL: Duration = Duration::from_millis(400);
/// Search radius around the previous anchor hit before falling back to the
/// whole search band. Row shifts (a hidden Mach line, for example) stay well
/// inside this margin.
const HINT_RADIUS: u32 = 32;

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

/// Bounding box of all visible search areas in window coordinates. The game
/// HUD lives in the upper-left corner, so this is much smaller than the whole
/// window; the individual search bands still absorb row shifts (for example a
/// Mach line that appears or hides).
fn capture_region(
    snapshot: &[TextItem],
    window_width: u32,
    window_height: u32,
) -> Option<wtaid_ocr::Region> {
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0_u32;
    let mut max_y = 0_u32;
    for item in snapshot.iter().filter(|item| item.visible) {
        let Some([x, y, width, height]) = item.scaled_search(window_width, window_height) else {
            continue;
        };
        let right = x.saturating_add(width);
        let bottom = y.saturating_add(height);
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(right);
        max_y = max_y.max(bottom);
    }
    (min_x < max_x && min_y < max_y).then(|| wtaid_ocr::Region {
        x: min_x,
        y: min_y,
        width: max_x - min_x,
        height: max_y - min_y,
    })
}

fn run(
    items: Arc<Mutex<Vec<TextItem>>>,
    sender: Sender<(usize, String)>,
    engine: NeuralOcr,
    active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    let mut live: Option<wtaid_ocr::LiveCapture> = None;
    let mut live_region: Option<wtaid_ocr::Region> = None;
    let mut last_window_size: Option<(u32, u32)> = None;
    let mut trackers: Vec<CounterTracker> = Vec::new();
    let mut anchors: Vec<Option<Anchor>> = Vec::new();
    let mut last_hits: Vec<Option<AnchorHit>> = Vec::new();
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
            last_hits = vec![None; snapshot.len()];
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
            live_region = None;
            last_window_size = None;
            std::thread::sleep(INTERVAL);
            continue;
        }
        was_active = true;
        if !snapshot.iter().any(|item| item.visible) {
            live = None;
            live_region = None;
            last_window_size = None;
            std::thread::sleep(INTERVAL);
            continue;
        }
        // One persistent capture session per sortie, one frame per pass.
        // Start with one full frame to learn the game resolution, then keep
        // only the union of the visible search rectangles (upper-left HUD
        // area); the session is dropped when the aircraft is left.
        if live.as_ref().is_none_or(wtaid_ocr::LiveCapture::is_closed) {
            live = wtaid_ocr::LiveCapture::start(wtaid_game::GAME_WINDOW_TITLE).ok();
            live_region = None;
            last_window_size = None;
        }
        let Some(window) = live.as_ref().and_then(wtaid_ocr::LiveCapture::frame) else {
            std::thread::sleep(INTERVAL);
            continue;
        };
        let window_size = (window.window_width, window.window_height);
        if last_window_size != Some(window_size) {
            last_window_size = Some(window_size);
            for tracked in &mut trackers {
                *tracked = CounterTracker::new();
            }
            last_hits.fill(None);
        }
        let Some(region) = capture_region(&snapshot, window_size.0, window_size.1) else {
            live = None;
            live_region = None;
            std::thread::sleep(INTERVAL);
            continue;
        };
        if live_region != Some(region) {
            if let Some(active) = &live {
                active.set_region(region);
            }
            live_region = Some(region);
        }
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
            let Some(search) = item.scaled_search(window_size.0, window_size.1) else {
                continue;
            };
            let (Some(local_x), Some(local_y)) = (
                search[0].checked_sub(window.region.x),
                search[1].checked_sub(window.region.y),
            ) else {
                continue;
            };
            let Some(frame) = window.crop(local_x, local_y, search[2], search[3]) else {
                continue;
            };
            let resolution = item.resolution_scale(window_size.1);
            let hint = last_hits.get(index).copied().flatten();
            let hit = match hint {
                Some(previous) => {
                    let near = anchor.search_near_scaled(
                        &frame.rgba,
                        frame.width,
                        frame.height,
                        resolution,
                        (previous.x, previous.y, HINT_RADIUS),
                    );
                    if near.score >= MIN_LABEL_SCORE {
                        near
                    } else {
                        anchor.search_scaled(&frame.rgba, frame.width, frame.height, resolution)
                    }
                }
                None => anchor.search_scaled(&frame.rgba, frame.width, frame.height, resolution),
            };
            if hit.score < MIN_LABEL_SCORE {
                last_hits[index] = None;
                continue;
            }
            last_hits[index] = Some(hit);
            let rect = anchor.value_rect_at(hit.x, hit.y, hit.scale);
            let Some(crop) = frame.crop(rect.x, rect.y, rect.width, rect.height) else {
                continue;
            };
            let boxes: Vec<(u32, u32, u32, u32)> =
                wtaid_glyphs::boxes(&crop.rgba, crop.width, crop.height)
                    .into_iter()
                    .map(|box_| (box_.x, box_.y, box_.width, box_.height))
                    .collect();
            let ocr_scale = item.ocr_scale_at(resolution);
            let Ok(text) =
                engine.read_boxes(&crop.rgba, crop.width, crop.height, ocr_scale, &boxes)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_region_is_the_union_of_visible_search_areas() {
        let mut first = TextItem {
            search: [50, 180, 220, 100],
            ..TextItem::default()
        };
        let mut second = TextItem {
            search: [60, 200, 230, 110],
            ..TextItem::default()
        };
        let hidden = TextItem {
            search: [900, 700, 100, 100],
            visible: false,
            ..TextItem::default()
        };
        let region =
            capture_region(&[first.clone(), second.clone(), hidden], 1920, 1080).expect("region");
        assert_eq!((region.x, region.y), (50, 180));
        assert_eq!((region.width, region.height), (240, 130));
        let big = capture_region(&[first.clone(), second.clone()], 3840, 2160).expect("4K region");
        assert_eq!((big.x, big.y, big.width, big.height), (100, 360, 480, 260));
        first.visible = false;
        second.visible = false;
        assert!(capture_region(&[first, second], 1920, 1080).is_none());
    }
}
