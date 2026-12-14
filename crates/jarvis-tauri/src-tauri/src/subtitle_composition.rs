//! A retained, transparent visual. CPU text rasterization stays in subtitle_d2d.
//! No swap chain, game handle, screen DC, animation loop or per-frame Present.
use crate::subtitle_d2d::RenderedSurface;
use std::time::Instant;
use windows::Win32::Foundation::{E_FAIL, HWND, POINT};
use windows::Win32::Graphics::{
    Direct3D::D3D_DRIVER_TYPE_HARDWARE,
    Direct3D11::{
        D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
        ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    },
    DirectComposition::{
        DCompositionCreateDevice, IDCompositionDevice, IDCompositionSurface, IDCompositionTarget,
        IDCompositionVisual,
    },
    Dxgi::{
        Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM},
        IDXGIDevice, IDXGISurface,
    },
};
use windows::core::{Error, Interface, Result};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Default, Clone, Copy, Debug)]
pub(super) struct PresentTiming {
    pub surface_us: u128,
    pub upload_us: u128,
    pub commit_us: u128,
    pub swp_us: u128,
    pub fg_changed: bool,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CanvasPlacement {
    pub needs_set_window_pos: bool,
    pub bounds: (i32, i32, i32, i32),
    pub dst_x: i32,
    pub dst_y: i32,
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompositionLifecycle {
    pub device_ready: bool,
    pub surface_cap: Option<(i32, i32)>,
    pub content_attached: bool,
    pub window_visible: bool,
    pub fallback: bool,
}

impl CompositionLifecycle {
    pub(crate) fn bucket_cap(w: i32, h: i32, max_w: i32, max_h: i32) -> (i32, i32) {
        let round_up = |v: i32, step: i32, cap: i32| -> i32 {
            let clamped = v.max(1).min(cap.max(1));
            (((clamped + step - 1) / step) * step).min(cap.max(1))
        };
        (round_up(w, 256, max_w), round_up(h, 64, max_h))
    }

    pub(crate) fn plan_present(&mut self, w: i32, h: i32, max_w: i32, max_h: i32) -> (bool, bool, (i32, i32)) {
        let (need_w, need_h) = Self::bucket_cap(w, h, max_w, max_h);
        let resized = match self.surface_cap {
            Some((cw, ch)) if cw >= w && ch >= h => false,
            Some((cw, ch)) => {
                self.surface_cap = Some((cw.max(need_w), ch.max(need_h)));
                true
            }
            None => {
                self.surface_cap = Some((need_w, need_h));
                true
            }
        };
        let rebind = resized || !self.content_attached;
        self.device_ready = true;
        self.content_attached = true;
        self.window_visible = true;
        (resized, rebind, self.surface_cap.unwrap())
    }

    pub(crate) fn plan_present_canvas(
        &mut self,
        w: i32,
        h: i32,
        max_w: i32,
        max_h: i32,
    ) -> (bool, bool, (i32, i32)) {
        let min_w = 1024.min(max_w.max(1));
        let min_h = 192.min(max_h.max(1));
        self.plan_present(w.max(min_w), h.max(min_h), max_w, max_h)
    }

    pub(crate) fn plan_canvas_placement(
        was_visible: bool,
        resized: bool,
        current_bounds: Option<(i32, i32, i32, i32)>,
        frame_rect: (i32, i32, i32, i32),
        cap: (i32, i32),
        virtual_screen: (i32, i32, i32, i32),
    ) -> CanvasPlacement {
        let (x, y, w, h) = frame_rect;
        let (cap_w, cap_h) = cap;
        let (vx, vy, vw, vh) = virtual_screen;
        if was_visible && !resized {
            if let Some((bx, by, cw, ch)) = current_bounds {
                if cw == cap_w
                    && ch == cap_h
                    && x >= bx
                    && y >= by
                    && x + w <= bx + cw
                    && y + h <= by + ch
                {
                    return CanvasPlacement {
                        needs_set_window_pos: false,
                        bounds: (bx, by, cw, ch),
                        dst_x: x - bx,
                        dst_y: y - by,
                    };
                }
            }
        }
        let max_bx = vx + (vw - cap_w).max(0);
        let max_by = vy + (vh - cap_h).max(0);
        let bx = (x + w / 2 - cap_w / 2).clamp(vx, max_bx);
        let by = (y + h - cap_h).clamp(vy, max_by);
        let dst_x = (x - bx).clamp(0, (cap_w - w).max(0));
        let dst_y = (y - by).clamp(0, (cap_h - h).max(0));
        CanvasPlacement {
            needs_set_window_pos: true,
            bounds: (bx, by, cap_w, cap_h),
            dst_x,
            dst_y,
        }
    }

    pub(crate) fn on_short_idle(&mut self) {
        if self.device_ready {
            self.content_attached = false;
        }
    }

    pub(crate) fn on_long_idle(&mut self) {
        if self.device_ready {
            self.content_attached = false;
            self.window_visible = false;
        }
    }

    #[cfg(test)]
    pub(crate) fn on_release(&mut self, fallback: bool) {
        self.device_ready = false;
        self.surface_cap = None;
        self.content_attached = false;
        self.window_visible = false;
        self.fallback = fallback;
    }
}

struct Popup(HWND);
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0.0);
        }
    }
}

pub(super) struct Composition {
    surface: Option<(i32, i32, IDCompositionSurface)>,
    scratch: Vec<u8>,
    visual: IDCompositionVisual,
    _target: IDCompositionTarget,
    compositor: IDCompositionDevice,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    popup: Popup,
    bounds: Option<(i32, i32, i32, i32)>,
    lifecycle: CompositionLifecycle,
}

impl Composition {
    // All objects are created, updated and released on the overlay's own STA.
    pub(super) fn new() -> Result<(Self, u128)> {
        let t0 = Instant::now();
        unsafe {
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.ok_or_else(|| Error::from_hresult(E_FAIL))?;
            let context = context.ok_or_else(|| Error::from_hresult(E_FAIL))?;
            let dxgi: IDXGIDevice = device.cast()?;
            let _ = dxgi.SetGPUThreadPriority(-2);
            let compositor: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                windows::core::w!("GameMateNativeSubtitleWindow").0,
                std::ptr::null(),
                WS_POPUP | WS_DISABLED,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return Err(Error::from_thread());
            }
            let popup = Popup(HWND(hwnd));
            if SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
                return Err(Error::from_thread());
            }
            let target = compositor.CreateTargetForHwnd(popup.0, true)?;
            let visual = compositor.CreateVisual()?;
            target.SetRoot(&visual)?;
            let device_us = t0.elapsed().as_micros();
            Ok((
                Self {
                    device,
                    context,
                    compositor,
                    visual,
                    popup,
                    _target: target,
                    surface: None,
                    scratch: Vec::new(),
                    bounds: None,
                    lifecycle: CompositionLifecycle {
                        device_ready: true,
                        ..Default::default()
                    },
                },
                device_us,
            ))
        }
    }

    pub(super) fn hide_short(&mut self) -> Result<bool> {
        let fg_before = unsafe { GetForegroundWindow() };
        if self.lifecycle.content_attached {
            unsafe {
                self.visual.SetContent(None)?;
                self.compositor.Commit()?;
            }
            self.lifecycle.on_short_idle();
        }
        let fg_after = unsafe { GetForegroundWindow() };
        Ok(fg_before != fg_after)
    }

    pub(super) fn hide_long(&mut self) -> bool {
        let fg_before = unsafe { GetForegroundWindow() };
        if self.lifecycle.window_visible {
            let _ = self.hide_short();
            unsafe {
                ShowWindow(self.popup.0.0, SW_HIDE);
            }
            self.bounds = None;
            self.lifecycle.on_long_idle();
        }
        let fg_after = unsafe { GetForegroundWindow() };
        fg_before != fg_after
    }

    pub(super) fn hide(&mut self) {
        self.hide_long();
    }

    pub(super) fn present(&mut self, frame: &RenderedSurface, x: i32, y: i32) -> Result<PresentTiming> {
        let (w, h) = (frame.width, frame.height);
        if w <= 0 || h <= 0 || frame.bgra.len() != w as usize * h as usize * 4 {
            return Err(Error::from_hresult(E_FAIL));
        }
        unsafe {
            let fg_before = GetForegroundWindow();
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let max_w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1920);
            let max_h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1080);
            let t_surf = Instant::now();
            let was_visible = self.lifecycle.window_visible;
            let (resized, rebind, (cap_w, cap_h)) =
                self.lifecycle.plan_present_canvas(w, h, max_w, max_h);
            let placement = CompositionLifecycle::plan_canvas_placement(
                was_visible,
                resized,
                self.bounds,
                (x, y, w, h),
                (cap_w, cap_h),
                (vx, vy, max_w, max_h),
            );
            if resized {
                let surface = self.compositor.CreateSurface(
                    cap_w as u32,
                    cap_h as u32,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )?;
                self.surface = Some((cap_w, cap_h, surface));
            }
            let surface_us = t_surf.elapsed().as_micros();

            let t_up = Instant::now();
            let surface = &self.surface.as_ref().unwrap().2;
            let mut offset = POINT::default();
            let atlas: IDXGISurface = surface.BeginDraw(None, &mut offset)?;
            let upload_res = (|| -> Result<()> {
                let tex: ID3D11Texture2D = atlas.cast()?;
                let desc = atlas.GetDesc()?;
                let left = offset.x as u32;
                let top = offset.y as u32;
                if left.saturating_add(cap_w as u32) > desc.Width
                    || top.saturating_add(cap_h as u32) > desc.Height
                {
                    return Err(Error::from_hresult(E_FAIL));
                }
                let region = D3D11_BOX {
                    left,
                    top,
                    right: left + cap_w as u32,
                    bottom: top + cap_h as u32,
                    front: 0,
                    back: 1,
                };
                if w == cap_w
                    && h == cap_h
                    && placement.dst_x == 0
                    && placement.dst_y == 0
                {
                    self.context.UpdateSubresource(
                        &tex,
                        0,
                        Some(&region),
                        frame.bgra.as_ptr().cast(),
                        cap_w as u32 * 4,
                        0,
                    );
                } else {
                    let needed = cap_w as usize * cap_h as usize * 4;
                    if self.scratch.len() != needed {
                        self.scratch.resize(needed, 0);
                    } else {
                        self.scratch.fill(0);
                    }
                    let copy_w = w.min(cap_w - placement.dst_x).max(0) as usize * 4;
                    let copy_h = h.min(cap_h - placement.dst_y).max(0) as usize;
                    let src_stride = w as usize * 4;
                    let dst_stride = cap_w as usize * 4;
                    for row in 0..copy_h {
                        let s0 = row * src_stride;
                        let d0 = (placement.dst_y as usize + row) * dst_stride
                            + placement.dst_x as usize * 4;
                        self.scratch[d0..d0 + copy_w]
                            .copy_from_slice(&frame.bgra[s0..s0 + copy_w]);
                    }
                    self.context.UpdateSubresource(
                        &tex,
                        0,
                        Some(&region),
                        self.scratch.as_ptr().cast(),
                        cap_w as u32 * 4,
                        0,
                    );
                }
                Ok(())
            })();
            drop(atlas);
            surface.EndDraw()?;
            upload_res?;
            let upload_us = t_up.elapsed().as_micros();

            let t_commit = Instant::now();
            if rebind {
                self.visual.SetContent(surface)?;
            }
            self.compositor.Commit()?;
            self.device.GetDeviceRemovedReason()?;
            let commit_us = t_commit.elapsed().as_micros();

            let mut swp_us = 0;
            if placement.needs_set_window_pos {
                let (bx, by, cw, ch) = placement.bounds;
                let t_swp = Instant::now();
                let flags = SWP_NOACTIVATE
                    | SWP_NOOWNERZORDER
                    | if !was_visible {
                        SWP_SHOWWINDOW
                    } else {
                        SWP_NOZORDER
                    };
                if SetWindowPos(self.popup.0.0, HWND_TOPMOST, bx, by, cw, ch, flags) == 0 {
                    return Err(Error::from_thread());
                }
                self.bounds = Some(placement.bounds);
                swp_us = t_swp.elapsed().as_micros();
            }
            let fg_after = GetForegroundWindow();
            Ok(PresentTiming {
                surface_us,
                upload_us,
                commit_us,
                swp_us,
                fg_changed: fg_before != fg_after,
            })
        }
    }
}
