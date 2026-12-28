use std::cell::RefCell;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null;

use windows::core::{implement, w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, POINTL, RECT, S_OK, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, ScreenToClient, HBRUSH, PAINTSTRUCT};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetSystemMetrics, IsZoomed,
    KillTimer, LoadCursorW, LoadImageW, PostQuitMessage, RegisterClassExW, SetCursor, SetTimer,
    TranslateMessage, CS_DBLCLKS, GWLP_USERDATA, HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
    HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_SIZEWE,
    IMAGE_ICON, LR_DEFAULTSIZE, MINMAXINFO, MSG, SIZE_MAXIMIZED, SIZE_MINIMIZED, SM_CXFRAME,
    SM_CXPADDEDBORDER, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, WM_ACTIVATE, WM_CHAR, WM_CLOSE,
    WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE,
    WM_NCHITTEST, WM_PAINT, WM_RBUTTONDOWN, WM_SETCURSOR, WM_SIZE, WM_SYSKEYDOWN, WM_TIMER,
    WM_XBUTTONDOWN, WNDCLASSEXW, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
    WS_THICKFRAME,
};

use crate::app::RDirApp;
use crate::d2d::D2dRenderer;
use crate::geom::{CursorKind, Modifiers, Pt};
use crate::worker::WM_APP_WORKER;

const TIMER_ANIM: usize = 1;
const TIMER_PERIODIC: usize = 2;
const WHEEL_DELTA: f32 = 120.0;
const IDC_IBEAM_VAL: PCWSTR = windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM;

struct WindowState {
    app: RDirApp,
    d2d: D2dRenderer,
    dpi: f32,
    tracking_mouse: bool,
    anim_timer_on: bool,
}

thread_local! {
    static STATE: RefCell<Option<Box<WindowState>>> = const { RefCell::new(None) };
}

pub fn apply_dwm_dark_mode(hwnd: isize, dark: bool) {
    let val: i32 = if dark { 1 } else { 0 };
    unsafe {
        let _ = DwmSetWindowAttribute(
            HWND(hwnd as *mut _),
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &val as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

#[implement(IDropTarget)]
struct RDirDropTarget {
    hwnd: isize,
}

impl RDirDropTarget {
    fn has_hdrop(data: windows::core::Ref<'_, IDataObject>) -> bool {
        let Some(obj) = data.as_ref() else {
            return false;
        };
        let fmt = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        unsafe { obj.QueryGetData(&fmt) == S_OK }
    }
}

impl IDropTarget_Impl for RDirDropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: windows::core::Ref<'_, IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let ok = RDirDropTarget::has_hdrop(pdataobj)
            && STATE.with(|s| {
                s.borrow()
                    .as_ref()
                    .is_some_and(|st| st.app.dialog.is_none() && !st.app.command_palette_open)
            });
        unsafe {
            if !pdweffect.is_null() {
                *pdweffect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
            }
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let ok = STATE.with(|s| {
            s.borrow()
                .as_ref()
                .is_some_and(|st| st.app.dialog.is_none() && !st.app.command_palette_open)
        });
        unsafe {
            if !pdweffect.is_null() {
                *pdweffect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: windows::core::Ref<'_, IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let Some(obj) = pdataobj.as_ref() else {
            return Ok(());
        };
        let fmt = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let mut paths = Vec::new();
        unsafe {
            if let Ok(mut medium) = obj.GetData(&fmt) {
                let hdrop = HDROP(medium.u.hGlobal.0);
                let count = DragQueryFileW(hdrop, u32::MAX, None).min(100_000);
                for i in 0..count {
                    let len = DragQueryFileW(hdrop, i, None);
                    if len == 0 || len > 32_768 {
                        continue;
                    }
                    let mut buf = vec![0u16; (len + 1) as usize];
                    let copied = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                    if copied > 0 {
                        paths.push(PathBuf::from(OsString::from_wide(&buf[..copied])));
                    }
                }
                ReleaseStgMedium(&mut medium);
            }
        }
        let mut client_pt = POINT { x: pt.x, y: pt.y };
        unsafe {
            let _ = ScreenToClient(HWND(self.hwnd as *mut _), &mut client_pt);
        }
        let applied = !paths.is_empty();
        STATE.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                let scale = st.dpi / 96.0;
                let dp = Pt::new(client_pt.x as f32 / scale, client_pt.y as f32 / scale);
                st.app.handle_dropped_files(paths, dp);
            }
        });
        unsafe {
            if !pdweffect.is_null() {
                *pdweffect = if applied {
                    DROPEFFECT_COPY
                } else {
                    DROPEFFECT_NONE
                };
            }
        }
        Ok(())
    }
}

pub fn run(initial_arg: Option<PathBuf>) -> i32 {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let ole_ok = OleInitialize(None).is_ok();

        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class_name = w!("RDirWin32WindowClass");

        let icon = LoadImageW(
            Some(hinst),
            PCWSTR(std::ptr::without_provenance::<u16>(1)),
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE,
        )
        .ok()
        .map(|h| HICON(h.0))
        .unwrap_or_default();

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR(null()),
            lpszClassName: class_name,
            hIconSm: icon,
        };
        let _ = RegisterClassExW(&wc);

        let cfg = rdir_core::AppConfig::load();
        let screen_w = GetSystemMetrics(SM_CXSCREEN).max(800);
        let screen_h = GetSystemMetrics(SM_CYSCREEN).max(600);
        let win_w = (cfg.window_width.clamp(780.0, 2400.0) as i32).min(screen_w - 40);
        let win_h = (cfg.window_height.clamp(440.0, 1400.0) as i32).min(screen_h - 60);
        let pos_x = ((screen_w - win_w) / 2).max(0);
        let pos_y = ((screen_h - win_h) / 2).max(0);

        let style =
            WS_POPUP | WS_THICKFRAME | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
        let Ok(hwnd) = CreateWindowExW(
            Default::default(),
            class_name,
            w!("Home - RDir"),
            style,
            pos_x,
            pos_y,
            win_w,
            win_h,
            None,
            None,
            Some(hinst),
            None,
        ) else {
            if ole_ok {
                OleUninitialize();
            }
            return 1;
        };

        // Enable native Win11 shadow + rounded corners + dark mode caption frame.
        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 1,
            cyBottomHeight: 0,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const _,
            std::mem::size_of_val(&corner) as u32,
        );
        apply_dwm_dark_mode(hwnd.0 as isize, cfg.dark_mode);

        let dpi = GetDpiForWindow(hwnd).max(96) as f32;
        let d2d = match D2dRenderer::new() {
            Ok(r) => r,
            Err(_) => {
                if ole_ok {
                    OleUninitialize();
                }
                return 2;
            }
        };
        let app = RDirApp::new(hwnd.0 as isize, initial_arg);
        STATE.with(|s| {
            *s.borrow_mut() = Some(Box::new(WindowState {
                app,
                d2d,
                dpi,
                tracking_mouse: false,
                anim_timer_on: false,
            }));
        });

        // Register native OLE inbound drop target
        let drop_target: IDropTarget = RDirDropTarget {
            hwnd: hwnd.0 as isize,
        }
        .into();
        let _ = RegisterDragDrop(hwnd, &drop_target);

        let _ = SetTimer(Some(hwnd), TIMER_PERIODIC, 500, None);
        let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(hwnd, SW_SHOW);
        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(hwnd);
        let _ = (COLORREF(0), GWLP_USERDATA);

        let mut msg = MSG::default();
        while windows::Win32::UI::WindowsAndMessaging::GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = RevokeDragDrop(hwnd);
        STATE.with(|s| {
            *s.borrow_mut() = None;
        });
        if ole_ok {
            OleUninitialize();
        }
        msg.wParam.0 as i32
    }
}

fn current_mods() -> Modifiers {
    unsafe {
        Modifiers {
            ctrl: (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0,
            shift: (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0,
            alt: (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0,
        }
    }
}

fn lparam_pt(lp: LPARAM, dpi: f32) -> Pt {
    let x = (lp.0 & 0xFFFF) as i16 as f32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
    let scale = dpi / 96.0;
    Pt::new(x / scale, y / scale)
}

fn sync_anim_timer(hwnd: HWND, st: &mut WindowState) {
    let want = st.app.needs_animation_timer() && !st.app.is_minimized;
    if want && !st.anim_timer_on {
        unsafe {
            let _ = SetTimer(Some(hwnd), TIMER_ANIM, 50, None);
        }
        st.anim_timer_on = true;
    } else if !want && st.anim_timer_on {
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ANIM);
        }
        st.anim_timer_on = false;
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => {
            if wp.0 != 0 && IsZoomed(hwnd).as_bool() {
                let params =
                    &mut *(lp.0 as *mut windows::Win32::UI::WindowsAndMessaging::NCCALCSIZE_PARAMS);
                let dpi_u32 = GetDpiForWindow(hwnd).max(96);
                let pad_x = GetSystemMetricsForDpi(SM_CXFRAME, dpi_u32)
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi_u32);
                let pad_y = GetSystemMetricsForDpi(SM_CXFRAME, dpi_u32)
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi_u32);
                params.rgrc[0].left += pad_x;
                params.rgrc[0].top += pad_y;
                params.rgrc[0].right -= pad_x;
                params.rgrc[0].bottom -= pad_y;
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let sx = (lp.0 & 0xFFFF) as i16 as i32;
            let sy = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut wr);
            let zoomed = IsZoomed(hwnd).as_bool();
            if !zoomed {
                let border = 6;
                let left = sx < wr.left + border;
                let right = sx >= wr.right - border;
                let top = sy < wr.top + border;
                let bottom = sy >= wr.bottom - border;
                let hit = match (left, right, top, bottom) {
                    (true, false, true, false) => Some(HTTOPLEFT),
                    (false, true, true, false) => Some(HTTOPRIGHT),
                    (true, false, false, true) => Some(HTBOTTOMLEFT),
                    (false, true, false, true) => Some(HTBOTTOMRIGHT),
                    (true, false, false, false) => Some(HTLEFT),
                    (false, true, false, false) => Some(HTRIGHT),
                    (false, false, true, false) => Some(HTTOP),
                    (false, false, false, true) => Some(HTBOTTOM),
                    _ => None,
                };
                if let Some(h) = hit {
                    return LRESULT(h as isize);
                }
            }
            let mut cp = POINT { x: sx, y: sy };
            let _ = ScreenToClient(hwnd, &mut cp);
            let is_caption = STATE.with(|s| {
                s.borrow().as_ref().is_some_and(|st| {
                    let scale = st.dpi / 96.0;
                    st.app
                        .is_in_caption_drag(Pt::new(cp.x as f32 / scale, cp.y as f32 / scale))
                })
            });
            LRESULT(if is_caption {
                HTCAPTION as isize
            } else {
                HTCLIENT as isize
            })
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(hwnd).max(96) as f32;
            let scale = dpi / 96.0;
            mmi.ptMinTrackSize.x = (780.0 * scale) as i32;
            mmi.ptMinTrackSize.y = (440.0 * scale) as i32;
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    let mut cr = RECT::default();
                    let _ = GetClientRect(hwnd, &mut cr);
                    let px_w = cr.right - cr.left;
                    let px_h = cr.bottom - cr.top;
                    if px_w > 0 && px_h > 0 {
                        st.app.drain_events();
                        let scale = st.dpi / 96.0;
                        let win_w = px_w as f32 / scale;
                        let win_h = px_h as f32 / scale;
                        let bg =
                            crate::theme::Palette::for_mode(st.app.config.dark_mode).bg_content;
                        if st.d2d.begin_frame(px_w, px_h, st.dpi, bg) {
                            st.app.render(&mut st.d2d, win_w, win_h);
                            st.d2d.end_frame_and_blit(hdc);
                        }
                        sync_anim_timer(hwnd, st);
                    }
                }
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_SIZE => {
            let kind = wp.0 as u32;
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    if kind == SIZE_MINIMIZED {
                        st.d2d.drop_backbuffer();
                        st.app.on_minimize();
                    } else {
                        let is_max = kind == SIZE_MAXIMIZED || IsZoomed(hwnd).as_bool();
                        st.app.on_restore_or_size(is_max, false);
                        st.app.invalidate();
                    }
                    sync_anim_timer(hwnd, st);
                }
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wp.0 & 0xFFFF) as f32;
            let suggested = &*(lp.0 as *const RECT);
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.dpi = new_dpi.max(96.0);
                    st.app.invalidate();
                }
            });
            let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
            );
            LRESULT(0)
        }
        WM_APP_WORKER => {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.app.drain_events();
                    st.app.invalidate();
                    sync_anim_timer(hwnd, st);
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    if wp.0 == TIMER_ANIM {
                        st.app.on_animation_timer();
                    } else if wp.0 == TIMER_PERIODIC {
                        st.app.on_periodic_timer();
                    }
                    sync_anim_timer(hwnd, st);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    if !st.tracking_mouse {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        if TrackMouseEvent(&mut tme).is_ok() {
                            st.tracking_mouse = true;
                        }
                    }
                    let pt = lparam_pt(lp, st.dpi);
                    st.app.on_mouse_move(pt, current_mods(), &st.d2d);
                    sync_anim_timer(hwnd, st);
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.tracking_mouse = false;
                    st.app.on_mouse_leave();
                }
            });
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lp.0 & 0xFFFF) as u32 == HTCLIENT {
                let kind = STATE.with(|s| {
                    s.borrow()
                        .as_ref()
                        .map(|st| st.app.cursor)
                        .unwrap_or_default()
                });
                let id = match kind {
                    CursorKind::ResizeEw => IDC_SIZEWE,
                    CursorKind::Text => IDC_IBEAM_VAL,
                    _ => IDC_ARROW,
                };
                if let Ok(cur) = LoadCursorW(None, id) {
                    let _ = SetCursor(Some(cur));
                }
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let _ = SetCapture(hwnd);
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    let pt = lparam_pt(lp, st.dpi);
                    st.app.on_left_down(pt, current_mods(), &st.d2d);
                    sync_anim_timer(hwnd, st);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    let pt = lparam_pt(lp, st.dpi);
                    st.app.on_left_up(pt, current_mods());
                    sync_anim_timer(hwnd, st);
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    let pt = lparam_pt(lp, st.dpi);
                    st.app.on_right_down(pt, current_mods());
                }
            });
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    let pt = lparam_pt(lp, st.dpi);
                    st.app.on_middle_down(pt);
                }
            });
            LRESULT(0)
        }
        WM_XBUTTONDOWN => {
            let btn = ((wp.0 >> 16) & 0xFFFF) as u16;
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    let pane = st.app.active_pane;
                    if btn == 1 {
                        st.app.go_back(pane);
                    } else if btn == 2 {
                        st.app.go_forward(pane);
                    }
                }
            });
            LRESULT(1)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32 / WHEEL_DELTA;
            let mut cp = POINT {
                x: (lp.0 & 0xFFFF) as i16 as i32,
                y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut cp);
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    let scale = st.dpi / 96.0;
                    st.app
                        .on_mouse_wheel(Pt::new(cp.x as f32 / scale, cp.y as f32 / scale), delta);
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = (wp.0 & 0xFFFF) as u16;
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.app.on_key_down(vk, current_mods());
                    sync_anim_timer(hwnd, st);
                }
            });
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wp.0 as u32) {
                STATE.with(|s| {
                    if let Some(st) = s.borrow_mut().as_mut() {
                        st.app.on_char(ch);
                        sync_anim_timer(hwnd, st);
                    }
                });
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xFFFF) == 0 {
                STATE.with(|s| {
                    if let Some(st) = s.borrow_mut().as_mut() {
                        st.app.popup_menu = None;
                        st.app.invalidate();
                    }
                });
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let allow = STATE.with(|s| {
                s.borrow_mut()
                    .as_mut()
                    .is_none_or(|st| st.app.on_close_requested())
            });
            if allow {
                let _ = KillTimer(Some(hwnd), TIMER_ANIM);
                let _ = KillTimer(Some(hwnd), TIMER_PERIODIC);
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
