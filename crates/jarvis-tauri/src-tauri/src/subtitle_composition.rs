//! A retained, transparent visual. CPU text rasterization stays in subtitle_d2d.
//! No swap chain, game handle, screen DC, animation loop or per-frame Present.
use crate::subtitle_d2d::RenderedSurface;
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
    visual: IDCompositionVisual,
    _target: IDCompositionTarget,
    compositor: IDCompositionDevice,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    popup: Popup,
    bounds: Option<(i32, i32, i32, i32)>,
}

impl Composition {
    // All objects are created, updated and released on the overlay's own STA.
    pub(super) fn new() -> Result<Self> {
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
            Ok(Self {
                device,
                context,
                compositor,
                visual,
                popup,
                _target: target,
                surface: None,
                bounds: None,
            })
        }
    }

    pub(super) fn hide(&mut self) {
        if self.bounds.take().is_some() {
            unsafe {
                ShowWindow(self.popup.0.0, SW_HIDE);
            }
        }
    }

    pub(super) fn present(&mut self, frame: &RenderedSurface, x: i32, y: i32) -> Result<()> {
        let (w, h) = (frame.width, frame.height);
        if w <= 0 || h <= 0 || frame.bgra.len() != w as usize * h as usize * 4 {
            return Err(Error::from_hresult(E_FAIL));
        }
        unsafe {
            let resized = !matches!(self.surface, Some((cw,ch,_)) if (cw,ch)==(w,h));
            if resized {
                let surface = self.compositor.CreateSurface(
                    w as u32,
                    h as u32,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )?;
                self.surface = Some((w, h, surface));
            }
            let surface = &self.surface.as_ref().unwrap().2;
            let mut offset = POINT::default();
            let atlas: IDXGISurface = surface.BeginDraw(None, &mut offset)?;
            // DirectComposition may pack small visuals into an atlas. Only write our rectangle.
            let uploaded = (|| -> Result<()> {
                let tex: ID3D11Texture2D = atlas.cast()?;
                let desc = atlas.GetDesc()?;
                let left = offset.x as u32;
                let top = offset.y as u32;
                if left.saturating_add(w as u32) > desc.Width
                    || top.saturating_add(h as u32) > desc.Height
                {
                    return Err(Error::from_hresult(E_FAIL));
                }
                let region = D3D11_BOX {
                    left,
                    top,
                    right: left + w as u32,
                    bottom: top + h as u32,
                    front: 0,
                    back: 1,
                };
                self.context.UpdateSubresource(
                    &tex,
                    0,
                    Some(&region),
                    frame.bgra.as_ptr().cast(),
                    w as u32 * 4,
                    0,
                );
                Ok(())
            })();
            drop(atlas);
            surface.EndDraw()?;
            uploaded?;
            if resized {
                self.visual.SetContent(surface)?;
            }
            self.compositor.Commit()?;
            self.device.GetDeviceRemovedReason()?;
            if self.bounds != Some((x, y, w, h)) {
                let flags = SWP_NOACTIVATE
                    | SWP_NOOWNERZORDER
                    | if self.bounds.is_none() {
                        SWP_SHOWWINDOW
                    } else {
                        SWP_NOZORDER
                    };
                if SetWindowPos(self.popup.0.0, HWND_TOPMOST, x, y, w, h, flags) == 0 {
                    return Err(Error::from_thread());
                }
                self.bounds = Some((x, y, w, h));
            }
            Ok(())
        }
    }
}
