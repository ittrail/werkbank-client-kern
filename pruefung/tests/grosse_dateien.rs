//! 200 MB in beide Richtungen, und der Speicher bleibt klein. Eigene Datei, weil hier jede Zuteilung gezählt wird.
mod gemeinsam;
use std::{alloc::{GlobalAlloc, Layout, System}, pin::Pin, sync::atomic::{AtomicUsize, Ordering::Relaxed}, task::{Context, Poll}};

use gemeinsam::*;
use tokio::io::{AsyncRead, ReadBuf};
use werkbank_leitung::*;

struct Counted;
static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { PEAK.fetch_max(NOW.fetch_add(l.size(), Relaxed) + l.size(), Relaxed); unsafe { System.alloc(l) } }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { NOW.fetch_sub(l.size(), Relaxed); unsafe { System.dealloc(p, l) } }
}
#[global_allocator]
static HEAP: Counted = Counted;
/// Höchststand seit dem Aufruf von mark, über dem damaligen
fn mark() -> impl Fn() -> usize { let at = NOW.load(Relaxed); PEAK.store(at, Relaxed); move || PEAK.load(Relaxed) - at }

const SIZE: u64 = 200 * 1024 * 1024;
const LIMIT: usize = 4 * 1024 * 1024;
/// Dasselbe Muster wie endless() in gegenseite.ts
fn byte(i: u64) -> u8 { (i.wrapping_mul(31) >> 3) as u8 }
struct Pattern(u64);
impl AsyncRead for Pattern {
    fn poll_read(mut self: Pin<&mut Self>, _cx: &mut Context<'_>, b: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        let n = b.remaining().min((SIZE - self.0) as usize);
        for (i, x) in b.initialize_unfilled_to(n).iter_mut().enumerate() { *x = byte(self.0 + i as u64); }
        b.advance(n);
        self.0 += n as u64;
        Poll::Ready(Ok(()))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn zweihundert_megabyte_in_beide_richtungen() {
    let (other, phone) = (Other::start(), Phone::new());
    other.js(format!("w.r = await w.road('Werkstatt-7319!'); w.a = await w.pc('Büro-PC', w.r, 'Werkstatt-7319!'); w.a.set({{ projects: [w.project('laden')] }}); w.a.asset('film', 'laden', 'film.mp4', w.Buffer.alloc(0), {{ endless: {SIZE}, type: 'video/mp4' }})")).await;
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    until("Stand", async || phone.hub.state().assets.len() == 1).await;
    let (id, project) = (phone.hub.state().assets[0].id.clone(), phone.hub.state().projects[0].id.clone());

    let (peak, start) = (mark(), std::time::Instant::now());
    let mut f = ok(phone.hub.file(FileKind::Asset, &id, None, None).await);
    assert_eq!(f.length, SIZE);
    let mut at = 0;
    while let Some(c) = ok(f.chunk().await) { for (i, b) in c.iter().enumerate() { assert!(*b == byte(at + i as u64), "Byte {}", at + i as u64); } at += c.len() as u64; }
    assert_eq!(at, SIZE);
    println!("herunter: {:?}, Speicher höchstens {} KB mehr", start.elapsed(), peak() / 1024);
    assert!(peak() < LIMIT);

    let (peak, start) = (mark(), std::time::Instant::now());
    let mut last = 0;
    ok(phone.hub.upload(&project, "film.mp4", SIZE, Pattern(0), move |n| { assert!(n >= last && n <= SIZE); last = n; }).await);
    println!("hinauf: {:?}, Speicher höchstens {} KB mehr", start.elapsed(), peak() / 1024);
    assert!(peak() < LIMIT);
    let got = other.js(format!("const g = w.a.got[0]; return [g.size, g.hash === await w.endlessHash({SIZE})]")).await;
    assert_eq!(got, serde_json::json!([SIZE, true]));

    // Wer nicht abnimmt, bremst drüben: Nichts läuft in den Speicher
    other.js("w.a.made = 0").await;
    let peak = mark();
    let mut f = ok(phone.hub.file(FileKind::Asset, &id, None, None).await);
    ok(f.chunk().await);
    wait(2000).await;
    assert!(peak() < LIMIT && other.js("return w.a.made").await.as_u64().unwrap() < 4_000_000);
    // und die Leitung bleibt für alles andere frei
    assert!(phone.hub.call("search", serde_json::json!(["x"])).await.is_ok());
}
