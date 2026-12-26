//! The window, behind one seam: the bridge calls a `Presenter`; the program gives the real one (minifb, the feature `window`), the tests a fake (docs/graphlink-render.md, "The window").
//! The toolkit is polled from the peer's own turn: no event loop, no thread. A window is addressed by the surface's name.

/// the raw pointer over a window; `wheel` is the total scrolled so far
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Pointer { pub x: Option<f64>, pub y: Option<f64>, pub down: bool, pub wheel: f64 }

pub trait Presenter {
    /// a window of `w` by `h` pixels, not resizable
    fn open(&mut self, key: &str, title: &str, w: usize, h: usize) -> Result<(), String>;
    /// show the frame (RGBA, `w` by `h`); this is also the turn of the toolkit's events
    fn present(&mut self, key: &str, w: usize, h: usize, rgba: &[u8]);
    fn pointer(&mut self, key: &str) -> Pointer;
    /// false once the person closed it (or it was never opened)
    fn is_open(&self, key: &str) -> bool;
    fn close(&mut self, key: &str);
}

#[cfg(feature = "window")]
pub use native::Native;

#[cfg(feature = "window")]
mod native {
    use super::{Pointer, Presenter};
    use minifb::{MouseButton, MouseMode, Window, WindowOptions};
    use std::collections::HashMap;

    /// minifb: windows by key, each with the total it has been scrolled
    #[derive(Default)]
    pub struct Native { windows: HashMap<String, (Window, f64)> }

    impl Presenter for Native {
        fn open(&mut self, key: &str, title: &str, w: usize, h: usize) -> Result<(), String> {
            let opts = WindowOptions { resize: false, ..WindowOptions::default() };
            let win = Window::new(title, w, h, opts).map_err(|e| format!("cannot open a window: {e}"))?;
            self.windows.insert(key.to_string(), (win, 0.0));
            Ok(())
        }
        fn present(&mut self, key: &str, w: usize, h: usize, rgba: &[u8]) {
            let Some((win, _)) = self.windows.get_mut(key) else { return };
            let px: Vec<u32> = rgba.chunks_exact(4).map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect();
            let _ = win.update_with_buffer(&px, w, h);
        }
        fn pointer(&mut self, key: &str) -> Pointer {
            let Some((win, total)) = self.windows.get_mut(key) else { return Pointer::default() };
            if let Some((_, dy)) = win.get_scroll_wheel() { *total += dy as f64; }
            let at = win.get_mouse_pos(MouseMode::Discard);
            Pointer { x: at.map(|p| p.0 as f64), y: at.map(|p| p.1 as f64), down: win.get_mouse_down(MouseButton::Left), wheel: *total }
        }
        fn is_open(&self, key: &str) -> bool { self.windows.get(key).is_some_and(|(w, _)| w.is_open()) }
        fn close(&mut self, key: &str) { self.windows.remove(key); }
    }
}
