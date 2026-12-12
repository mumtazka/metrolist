use super::{DragUpdate, Placement, SurfaceFrame};
use std::{ffi::c_void, ptr, slice};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, SIZE},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BLENDFUNCTION, CreateCompatibleDC,
        CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC, HGDIOBJ,
        SelectObject,
    },
    System::SystemServices::SS_NOTIFY,
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
        WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, EnumWindows, FindWindowExW,
            FindWindowW, GetClientRect, GetCursorPos, HWND_BOTTOM, IsWindow, MSG, PM_REMOVE,
            PeekMessageW, SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_SHOWWINDOW, SendMessageTimeoutW,
            SetWindowPos, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WM_LBUTTONDOWN,
            WS_CHILD, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        },
    },
};

fn wallpaper_host() -> HWND {
    unsafe extern "system" fn find(window: HWND, result: LPARAM) -> i32 {
        unsafe {
            if FindWindowExW(
                window,
                ptr::null_mut(),
                windows_sys::w!("SHELLDLL_DefView"),
                ptr::null(),
            )
            .is_null()
            {
                return 1;
            }
            let worker = FindWindowExW(
                ptr::null_mut(),
                window,
                windows_sys::w!("WorkerW"),
                ptr::null(),
            );
            if worker.is_null() {
                return 1;
            }
            *(result as *mut HWND) = worker;
            0
        }
    }

    unsafe {
        let progman = FindWindowW(windows_sys::w!("Progman"), ptr::null());
        if progman.is_null() {
            return ptr::null_mut();
        }
        let mut worker: HWND = ptr::null_mut();
        EnumWindows(Some(find), &mut worker as *mut HWND as LPARAM);
        if worker.is_null() {
            // Explorer creates a wallpaper host in response to this message.
            SendMessageTimeoutW(
                progman,
                0x052C,
                0xD,
                1,
                SMTO_ABORTIFHUNG,
                750,
                ptr::null_mut(),
            );
            worker = FindWindowExW(
                progman,
                ptr::null_mut(),
                windows_sys::w!("WorkerW"),
                ptr::null(),
            );
            if worker.is_null() {
                EnumWindows(Some(find), &mut worker as *mut HWND as LPARAM);
            }
        }
        worker
    }
}

pub struct Wallpaper {
    host: HWND,
    window: HWND,
    bitmap: Option<Bitmap>,
    shown: Option<SurfaceFrame>,
    location: (i32, i32),
    press: Option<POINT>,
    drag: Option<DragUpdate>,
}

impl Wallpaper {
    pub fn open(placement: Placement) -> Result<Self, String> {
        let host = wallpaper_host();
        if host.is_null() {
            return Err("Explorer's wallpaper host is unavailable.".into());
        }
        let (hit_test, notify) = match placement {
            Placement::Bottom(_) => (WS_EX_TRANSPARENT, 0),
            Placement::Lyrics { .. } => (0, SS_NOTIFY),
        };
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | hit_test | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows_sys::w!("Static"),
                ptr::null(),
                WS_CHILD | notify,
                0,
                0,
                0,
                0,
                host,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if window.is_null() {
            return Err("Windows could not create the CAVA wallpaper layer.".into());
        }
        Ok(Self {
            host,
            window,
            bitmap: None,
            shown: None,
            location: (-1, -1),
            press: None,
            drag: None,
        })
    }

    pub fn take_drag(&mut self) -> Option<DragUpdate> {
        self.drag.take()
    }

    pub fn tick(&mut self, frame: SurfaceFrame) -> Result<bool, String> {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.hwnd == self.window && msg.message == WM_LBUTTONDOWN && frame.accepts_input()
                {
                    self.press = Some(msg.pt);
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some(previous) = self.press {
                let mut current = previous;
                GetCursorPos(&mut current);
                let finished = GetAsyncKeyState(i32::from(VK_LBUTTON)) >= 0;
                self.drag = Some(DragUpdate {
                    dx: current.x - previous.x,
                    dy: current.y - previous.y,
                    finished,
                });
                self.press = (!finished).then_some(current);
            }
            let mut host_rect = RECT::default();
            if IsWindow(self.window) == 0 || GetClientRect(self.host, &mut host_rect) == 0 {
                return Err("Explorer closed the CAVA wallpaper layer.".into());
            }
            let (target_width, target_height) = frame.placement.size();
            let width = if target_width == 0 {
                host_rect.right
            } else {
                host_rect.right.min(target_width as i32)
            };
            let height = host_rect.bottom.min(target_height as i32);
            if width <= 0 || height <= 0 {
                return Ok(false);
            }
            let (left, top) = match frame.placement {
                Placement::Bottom(_) => (0, host_rect.bottom - height),
                Placement::Lyrics { x, y } => (
                    x.clamp(0, host_rect.right - width),
                    y.clamp(0, host_rect.bottom - height),
                ),
            };
            let resize = self
                .bitmap
                .as_ref()
                .is_none_or(|bitmap| bitmap.size != (width, height));
            if resize {
                self.bitmap = Some(Bitmap::new(width, height)?);
                self.shown = None;
            }
            if resize || self.location != (left, top) {
                if SetWindowPos(
                    self.window,
                    HWND_BOTTOM,
                    left,
                    top,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                ) == 0
                {
                    return Err("Windows could not position the wallpaper widget.".into());
                }
                self.location = (left, top);
            }
            if self.shown.as_ref() != Some(&frame) {
                let bitmap = self.bitmap.as_mut().expect("wallpaper bitmap");
                let pixels =
                    slice::from_raw_parts_mut(bitmap.bits, width as usize * height as usize);
                frame.draw(pixels, width as usize, height as usize);
                let size = SIZE {
                    cx: width,
                    cy: height,
                };
                let origin = POINT::default();
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                // Keep the child window at the location set relative to its host.
                if UpdateLayeredWindow(
                    self.window,
                    ptr::null_mut(),
                    ptr::null(),
                    &size,
                    bitmap.dc,
                    &origin,
                    0,
                    &blend,
                    ULW_ALPHA,
                ) == 0
                {
                    return Err("Windows could not draw the CAVA wallpaper layer.".into());
                }
                self.shown = Some(frame);
            }
        }
        Ok(true)
    }
}

impl Drop for Wallpaper {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.window);
        }
    }
}

struct Bitmap {
    size: (i32, i32),
    dc: HDC,
    handle: HBITMAP,
    original: HGDIOBJ,
    bits: *mut u32,
}

impl Bitmap {
    fn new(width: i32, height: i32) -> Result<Self, String> {
        if width > 16384 || height > 4096 {
            return Err("Unsupported CAVA wallpaper size.".into());
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = std::mem::size_of_val(&info.bmiHeader) as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = ptr::null_mut();
        let error = "Windows could not allocate the CAVA wallpaper bitmap.";
        unsafe {
            let dc = CreateCompatibleDC(ptr::null_mut());
            if dc.is_null() {
                return Err(error.into());
            }
            let handle = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            if handle.is_null() || bits.is_null() {
                if !handle.is_null() {
                    DeleteObject(handle);
                }
                DeleteDC(dc);
                return Err(error.into());
            }
            let original = SelectObject(dc, handle);
            if original.is_null() {
                DeleteObject(handle);
                DeleteDC(dc);
                return Err(error.into());
            }
            Ok(Self {
                size: (width, height),
                dc,
                handle,
                original,
                bits: bits.cast(),
            })
        }
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.original);
            DeleteObject(self.handle);
            DeleteDC(self.dc);
        }
    }
}
