use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::{implement, w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, POINTL, RECT, S_OK, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, ScreenToClient, HBRUSH, PAINTSTRUCT};
use windows::Win32::Graphics::Gdi::{MonitorFromRect, MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE,
    DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETSTATE, ABM_GETTASKBARPOS,
    ABS_AUTOHIDE, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetSystemMetrics, IsZoomed,
    KillTimer, LoadCursorW, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassExW, SetCursor,
    SetTimer, ShowWindow, SystemParametersInfoW, TranslateMessage, CS_DBLCLKS, GWLP_USERDATA,
    HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP,
    HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_SIZEWE, IMAGE_ICON, LR_DEFAULTSIZE, MINMAXINFO, MSG,
    SIZE_MAXIMIZED, SIZE_MINIMIZED, SM_CXFRAME, SM_CXPADDEDBORDER, SM_CXSCREEN, SM_CYFRAME,
    SM_CYSCREEN, SPI_GETWORKAREA, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, WM_ACTIVATE,
    WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT,
    WM_RBUTTONDOWN, WM_SETCURSOR, WM_SIZE, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WM_XBUTTONDOWN,
    WNDCLASSEXW, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};

use crate::app::{PendingWindowCmd, RDirApp};
use crate::d2d::D2dRenderer;
use crate::geom::{CursorKind, Modifiers, Pt};
use crate::worker::WM_APP_WORKER;

const TIMER_ANIM: usize = 1;
const TIMER_PERIODIC: usize = 2;
const WHEEL_DELTA: f32 = 120.0;
const IDC_IBEAM_VAL: PCWSTR = windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM;
const WM_DEVICECHANGE: u32 = 0x0219;
const DBT_DEVICEARRIVAL: usize = 0x8000;
const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;
const WM_IME_STARTCOMPOSITION: u32 = 0x010D;
const WM_MOUSEHWHEEL: u32 = 0x020E;
const CFS_POINT: u32 = 0x0002;
const MK_SHIFT_FLAG: u32 = 0x0004;
const MK_CONTROL_FLAG: u32 = 0x0008;

#[repr(C)]
struct CompositionForm {
    style: u32,
    current_pos: POINT,
    area: RECT,
}

#[link(name = "imm32")]
extern "system" {
    fn ImmGetContext(hwnd: isize) -> isize;
    fn ImmSetCompositionWindow(himc: isize, lp_comp_form: *const CompositionForm) -> i32;
    fn ImmReleaseContext(hwnd: isize, himc: isize) -> i32;
}

struct WindowState {
    app: RDirApp,
    d2d: D2dRenderer,
    dpi: f32,
    tracking_mouse: bool,
    anim_timer_ms: u32,
    pending_high_surrogate: Option<u16>,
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
    has_files: AtomicBool,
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

    fn can_accept_at(&self, pt: &POINTL) -> bool {
        if !self.has_files.load(Ordering::Acquire) {
            return false;
        }
        let mut client_pt = POINT { x: pt.x, y: pt.y };
        unsafe {
            let _ = ScreenToClient(HWND(self.hwnd as *mut _), &mut client_pt);
        }
        STATE.with(|s| {
            let Ok(borrow) = s.try_borrow() else {
                return false;
            };
            let Some(st) = borrow.as_ref() else {
                return false;
            };
            let scale = st.dpi / 96.0;
            let dp = Pt::new(client_pt.x as f32 / scale, client_pt.y as f32 / scale);
            st.app.can_accept_external_drop(dp)
        })
    }
}

fn choose_drop_effect(key_state: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> DROPEFFECT {
    let want_move = (key_state.0 & MK_SHIFT_FLAG) != 0 && (key_state.0 & MK_CONTROL_FLAG) == 0;
    if want_move && (allowed.0 & DROPEFFECT_MOVE.0) != 0 {
        DROPEFFECT_MOVE
    } else if (allowed.0 & DROPEFFECT_COPY.0) != 0 {
        DROPEFFECT_COPY
    } else if (allowed.0 & DROPEFFECT_MOVE.0) != 0 {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY
    }
}

impl IDropTarget_Impl for RDirDropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: windows::core::Ref<'_, IDataObject>,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let has = RDirDropTarget::has_hdrop(pdataobj);
            self.has_files.store(has, Ordering::Release);
            let ok = has && self.can_accept_at(pt);
            unsafe {
                if !pdweffect.is_null() {
                    *pdweffect = if ok {
                        choose_drop_effect(grfkeystate, *pdweffect)
                    } else {
                        DROPEFFECT_NONE
                    };
                }
            }
        }));
        Ok(())
    }

    fn DragOver(
        &self,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let ok = self.can_accept_at(pt);
            unsafe {
                if !pdweffect.is_null() {
                    *pdweffect = if ok {
                        choose_drop_effect(grfkeystate, *pdweffect)
                    } else {
                        DROPEFFECT_NONE
                    };
                }
            }
        }));
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.has_files.store(false, Ordering::Release);
        }));
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: windows::core::Ref<'_, IDataObject>,
        grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let can_accept = self.can_accept_at(pt);
            self.has_files.store(false, Ordering::Release);
            let allowed = unsafe {
                if !pdweffect.is_null() {
                    *pdweffect
                } else {
                    DROPEFFECT_COPY
                }
            };
            let effect = choose_drop_effect(grfkeystate, allowed);
            let is_move = effect == DROPEFFECT_MOVE;
            let Some(obj) = pdataobj.as_ref().filter(|_| can_accept) else {
                unsafe {
                    if !pdweffect.is_null() {
                        *pdweffect = DROPEFFECT_NONE;
                    }
                }
                return;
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
                    if medium.tymed == TYMED_HGLOBAL.0 as u32 && !medium.u.hGlobal.0.is_null() {
                        paths = rdir_core::parse_hdrop_hglobal(
                            medium.u.hGlobal.0,
                            100_000,
                            16 * 1024 * 1024,
                        );
                    }
                    ReleaseStgMedium(&mut medium);
                }
            }
            let mut client_pt = POINT { x: pt.x, y: pt.y };
            unsafe {
                let _ = ScreenToClient(HWND(self.hwnd as *mut _), &mut client_pt);
            }
            let mut applied = false;
            if !paths.is_empty() {
                STATE.with(|s| {
                    if let Ok(mut borrow) = s.try_borrow_mut() {
                        if let Some(st) = borrow.as_mut() {
                            let scale = st.dpi / 96.0;
                            let dp =
                                Pt::new(client_pt.x as f32 / scale, client_pt.y as f32 / scale);
                            applied = st.app.handle_dropped_files(paths, dp, is_move);
                        }
                    }
                });
            }
            // Never return DROPEFFECT_MOVE on async/dialog drops — returning DROPEFFECT_MOVE
            // instructs OLE sources to delete source files immediately before RDir finishes!
            unsafe {
                if !pdweffect.is_null() {
                    *pdweffect = if applied {
                        if (allowed.0 & DROPEFFECT_COPY.0) != 0 {
                            DROPEFFECT_COPY
                        } else {
                            DROPEFFECT_NONE
                        }
                    } else {
                        DROPEFFECT_NONE
                    };
                }
            }
        }));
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
        let sys_dpi = GetDpiForSystem().max(96) as f32;
        let sys_scale = sys_dpi / 96.0;
        let mut work = RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(SM_CXSCREEN).max(800),
            bottom: GetSystemMetrics(SM_CYSCREEN).max(600),
        };
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut _ as *mut _),
            Default::default(),
        );
        let work_w = (work.right - work.left).max(800);
        let work_h = (work.bottom - work.top).max(480);
        let win_w = ((cfg.window_width.clamp(780.0, 2400.0) * sys_scale) as i32).min(work_w);
        let win_h = ((cfg.window_height.clamp(440.0, 1400.0) * sys_scale) as i32).min(work_h);
        let pos_x = work.left + ((work_w - win_w) / 2).max(0);
        let pos_y = work.top + ((work_h - win_h) / 2).max(0);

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
                anim_timer_ms: 0,
                pending_high_surrogate: None,
            }));
        });

        // Register native OLE inbound drop target
        let drop_target: IDropTarget = RDirDropTarget {
            hwnd: hwnd.0 as isize,
            has_files: AtomicBool::new(false),
        }
        .into();
        let _ = RegisterDragDrop(hwnd, &drop_target);

        let _ = SetTimer(Some(hwnd), TIMER_PERIODIC, 500, None);
        let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(hwnd, SW_SHOW);
        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(hwnd);
        let _ = (COLORREF(0), GWLP_USERDATA);

        let mut msg = MSG::default();
        loop {
            let ret = windows::Win32::UI::WindowsAndMessaging::GetMessageW(&mut msg, None, 0, 0).0;
            if ret <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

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
    let want_ms = if st.app.is_minimized {
        0
    } else {
        st.app.anim_timer_interval_ms().unwrap_or(0)
    };
    if want_ms != st.anim_timer_ms {
        unsafe {
            if want_ms == 0 {
                let _ = KillTimer(Some(hwnd), TIMER_ANIM);
            } else {
                let _ = SetTimer(Some(hwnd), TIMER_ANIM, want_ms, None);
            }
        }
        st.anim_timer_ms = want_ms;
    }
}

fn drain_pending_cmds(hwnd: HWND) {
    loop {
        let cmds = STATE.with(|s| {
            let Ok(mut borrow) = s.try_borrow_mut() else {
                return Vec::new();
            };
            borrow
                .as_mut()
                .map(|st| st.app.take_pending_cmds())
                .unwrap_or_default()
        });
        if cmds.is_empty() {
            break;
        }
        for cmd in cmds {
            unsafe {
                match cmd {
                    PendingWindowCmd::Minimize => {
                        let _ = ReleaseCapture();
                        let _ = ShowWindow(hwnd, SW_MINIMIZE);
                    }
                    PendingWindowCmd::ToggleMaximize => {
                        let _ = ReleaseCapture();
                        let _ = ShowWindow(
                            hwnd,
                            if IsZoomed(hwnd).as_bool() {
                                SW_RESTORE
                            } else {
                                SW_MAXIMIZE
                            },
                        );
                    }
                    PendingWindowCmd::Close => {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    PendingWindowCmd::StartExternalDrag(paths) => {
                        let _ = ReleaseCapture();
                        let res =
                            rdir_core::start_external_file_drag_with_hwnd(hwnd.0 as isize, &paths);
                        STATE.with(|s| {
                            if let Ok(mut borrow) = s.try_borrow_mut() {
                                if let Some(st) = borrow.as_mut() {
                                    st.app.on_external_drag_finished(paths, res);
                                    sync_anim_timer(hwnd, st);
                                }
                            }
                        });
                    }
                }
            }
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        wnd_proc_inner(hwnd, msg, wp, lp)
    }))
    .unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wp, lp))
}

unsafe fn wnd_proc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => {
            if wp.0 != 0 && lp.0 != 0 && IsZoomed(hwnd).as_bool() {
                let params =
                    &mut *(lp.0 as *mut windows::Win32::UI::WindowsAndMessaging::NCCALCSIZE_PARAMS);
                let dpi_u32 = GetDpiForWindow(hwnd).max(96);
                let pad_x = GetSystemMetricsForDpi(SM_CXFRAME, dpi_u32)
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi_u32);
                let pad_y = GetSystemMetricsForDpi(SM_CYFRAME, dpi_u32)
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi_u32);
                params.rgrc[0].left += pad_x;
                params.rgrc[0].top += pad_y;
                params.rgrc[0].right -= pad_x;
                params.rgrc[0].bottom -= pad_y;

                // Keep a 2px margin on auto-hide taskbar edges (supports secondary monitors too).
                let mut abd = APPBARDATA {
                    cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                    ..Default::default()
                };
                if (SHAppBarMessage(ABM_GETSTATE, &mut abd) & ABS_AUTOHIDE as usize) != 0 {
                    if SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) != 0 {
                        let mon_tb = MonitorFromRect(&abd.rc, MONITOR_DEFAULTTONEAREST);
                        let mon_win = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        if mon_tb == mon_win {
                            match abd.uEdge {
                                ABE_LEFT => params.rgrc[0].left += 2,
                                ABE_TOP => params.rgrc[0].top += 2,
                                ABE_RIGHT => params.rgrc[0].right -= 2,
                                ABE_BOTTOM => params.rgrc[0].bottom -= 2,
                                _ => {}
                            }
                        } else {
                            params.rgrc[0].bottom -= 2;
                        }
                    } else {
                        params.rgrc[0].bottom -= 2;
                    }
                }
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
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let border = ((6.0 * dpi / 96.0).round() as i32).max(6);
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
                s.try_borrow().ok().is_some_and(|b| {
                    b.as_ref().is_some_and(|st| {
                        let scale = st.dpi / 96.0;
                        st.app
                            .is_in_caption_drag(Pt::new(cp.x as f32 / scale, cp.y as f32 / scale))
                    })
                })
            });
            LRESULT(if is_caption {
                HTCAPTION as isize
            } else {
                HTCLIENT as isize
            })
        }
        WM_GETMINMAXINFO => {
            if lp.0 == 0 {
                return LRESULT(0);
            }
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
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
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
                                if st.d2d.end_frame_and_blit(hdc) {
                                    let _ = st.d2d.recreate_target();
                                    st.app.on_d2d_device_lost();
                                    st.app.invalidate();
                                }
                            }
                            sync_anim_timer(hwnd, st);
                        }
                    }
                }
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_SIZE => {
            let kind = wp.0 as u32;
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        if kind == SIZE_MINIMIZED {
                            st.d2d.drop_backbuffer();
                            st.app.on_minimize();
                        } else {
                            let is_max = kind == SIZE_MAXIMIZED || IsZoomed(hwnd).as_bool();
                            let lw = (lp.0 & 0xFFFF) as u16 as f32;
                            let lh = ((lp.0 >> 16) & 0xFFFF) as u16 as f32;
                            let scale = st.dpi / 96.0;
                            let live = if lw > 0.0 && lh > 0.0 {
                                Some((lw / scale, lh / scale))
                            } else {
                                None
                            };
                            st.app.on_restore_or_size(is_max, false, live);
                            st.app.invalidate();
                        }
                        sync_anim_timer(hwnd, st);
                    }
                }
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            if lp.0 == 0 {
                return LRESULT(0);
            }
            let new_dpi = (wp.0 & 0xFFFF) as f32;
            let suggested = &*(lp.0 as *const RECT);
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        st.dpi = new_dpi.max(96.0);
                        st.app.invalidate();
                    }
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
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        st.app.drain_events();
                        st.app.invalidate();
                        sync_anim_timer(hwnd, st);
                    }
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        if wp.0 == TIMER_ANIM {
                            st.app.on_animation_timer();
                        } else if wp.0 == TIMER_PERIODIC {
                            st.app.on_periodic_timer();
                        }
                        sync_anim_timer(hwnd, st);
                    }
                }
            });
            drain_pending_cmds(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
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
                }
            });
            drain_pending_cmds(hwnd);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        st.tracking_mouse = false;
                        st.app.on_mouse_leave();
                    }
                }
            });
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        st.app.on_capture_lost();
                        sync_anim_timer(hwnd, st);
                    }
                }
            });
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lp.0 & 0xFFFF) as u32 == HTCLIENT {
                let kind = STATE.with(|s| {
                    s.try_borrow()
                        .ok()
                        .and_then(|b| b.as_ref().map(|st| st.app.cursor))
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
            let is_dbl = msg == WM_LBUTTONDBLCLK;
            let _ = SetCapture(hwnd);
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        let pt = lparam_pt(lp, st.dpi);
                        if is_dbl {
                            st.app.on_left_double_click(pt, current_mods(), &st.d2d);
                        } else {
                            st.app.on_left_down(pt, current_mods(), &st.d2d);
                        }
                        sync_anim_timer(hwnd, st);
                    }
                }
            });
            drain_pending_cmds(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // Process on_left_up BEFORE ReleaseCapture() — ReleaseCapture synchronously
            // dispatches WM_CAPTURECHANGED which clears active_drag and collapse_selection_on_up!
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        let pt = lparam_pt(lp, st.dpi);
                        st.app.on_left_up(pt, current_mods());
                        sync_anim_timer(hwnd, st);
                    }
                }
            });
            let _ = ReleaseCapture();
            drain_pending_cmds(hwnd);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        let pt = lparam_pt(lp, st.dpi);
                        st.app.on_right_down(pt, current_mods());
                    }
                }
            });
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        let pt = lparam_pt(lp, st.dpi);
                        st.app.on_middle_down(pt);
                    }
                }
            });
            LRESULT(0)
        }
        WM_XBUTTONDOWN => {
            let btn = ((wp.0 >> 16) & 0xFFFF) as u16;
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        if st.app.can_handle_nav_xbutton() {
                            let pane = st.app.active_pane;
                            if btn == 1 {
                                st.app.go_back(pane);
                            } else if btn == 2 {
                                st.app.go_forward(pane);
                            }
                        }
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
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        let scale = st.dpi / 96.0;
                        st.app.on_mouse_wheel(
                            Pt::new(cp.x as f32 / scale, cp.y as f32 / scale),
                            delta,
                            current_mods(),
                        );
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEHWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32 / WHEEL_DELTA;
            let mut cp = POINT {
                x: (lp.0 & 0xFFFF) as i16 as i32,
                y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut cp);
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        let scale = st.dpi / 96.0;
                        st.app.on_mouse_hwheel(
                            Pt::new(cp.x as f32 / scale, cp.y as f32 / scale),
                            delta,
                        );
                    }
                }
            });
            LRESULT(0)
        }
        WM_DEVICECHANGE => {
            if wp.0 == DBT_DEVICEARRIVAL || wp.0 == DBT_DEVICEREMOVECOMPLETE {
                STATE.with(|s| {
                    if let Ok(mut borrow) = s.try_borrow_mut() {
                        if let Some(st) = borrow.as_mut() {
                            st.app.on_device_change();
                        }
                    }
                });
            }
            LRESULT(1)
        }
        WM_IME_STARTCOMPOSITION => {
            let pos_opt = STATE.with(|s| {
                s.try_borrow().ok().and_then(|b| {
                    b.as_ref()
                        .and_then(|st| st.app.focused_input_ime_pos(st.dpi))
                })
            });
            if let Some((ix, iy)) = pos_opt {
                let himc = ImmGetContext(hwnd.0 as isize);
                if himc != 0 {
                    let cf = CompositionForm {
                        style: CFS_POINT,
                        current_pos: POINT { x: ix, y: iy },
                        area: RECT::default(),
                    };
                    let _ = ImmSetCompositionWindow(himc, &cf);
                    let _ = ImmReleaseContext(hwnd.0 as isize, himc);
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = (wp.0 & 0xFFFF) as u16;
            let handled = STATE.with(|s| {
                let Ok(mut borrow) = s.try_borrow_mut() else {
                    return false;
                };
                if let Some(st) = borrow.as_mut() {
                    let h = st.app.on_key_down(vk, current_mods());
                    sync_anim_timer(hwnd, st);
                    h
                } else {
                    false
                }
            });
            drain_pending_cmds(hwnd);
            if msg == WM_SYSKEYDOWN && !handled {
                DefWindowProcW(hwnd, msg, wp, lp)
            } else {
                LRESULT(0)
            }
        }
        WM_KEYUP | WM_SYSKEYUP => {
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        st.app.mods = current_mods();
                    }
                }
            });
            if msg == WM_SYSKEYUP {
                DefWindowProcW(hwnd, msg, wp, lp)
            } else {
                LRESULT(0)
            }
        }
        WM_CHAR => {
            let code = (wp.0 & 0xFFFF) as u16;
            let live_mods = current_mods();
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        st.app.mods = live_mods;
                        let decoded = if (0xD800..=0xDBFF).contains(&code) {
                            st.pending_high_surrogate = Some(code);
                            None
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            st.pending_high_surrogate.take().and_then(|hi| {
                                char::decode_utf16([hi, code]).next().and_then(Result::ok)
                            })
                        } else {
                            st.pending_high_surrogate = None;
                            char::from_u32(code as u32)
                        };
                        if let Some(ch) = decoded {
                            st.app.on_char(ch);
                            sync_anim_timer(hwnd, st);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xFFFF) == 0 {
                STATE.with(|s| {
                    if let Ok(mut borrow) = s.try_borrow_mut() {
                        if let Some(st) = borrow.as_mut() {
                            st.app.on_deactivate();
                        }
                    }
                });
            }
            // Forward to DefWindowProcW so Windows calls SetFocus(hwnd) on activation.
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CLOSE => {
            let (allow, wait_cancel) = STATE.with(|s| {
                s.try_borrow_mut()
                    .ok()
                    .and_then(|mut b| {
                        b.as_mut().map(|st| {
                            (
                                st.app.on_close_requested(),
                                st.app.had_cancelled_tasks_on_close(),
                            )
                        })
                    })
                    .unwrap_or((true, false))
            });
            if allow {
                if wait_cancel {
                    let deadline =
                        std::time::Instant::now() + std::time::Duration::from_millis(300);
                    while std::time::Instant::now() < deadline {
                        let done = STATE.with(|s| {
                            s.try_borrow_mut()
                                .ok()
                                .and_then(|mut b| {
                                    b.as_mut().map(|st| {
                                        st.app.drain_events();
                                        st.app.active_tasks.is_empty()
                                    })
                                })
                                .unwrap_or(true)
                        });
                        if done {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(15));
                    }
                }
                let _ = KillTimer(Some(hwnd), TIMER_ANIM);
                let _ = KillTimer(Some(hwnd), TIMER_PERIODIC);
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            STATE.with(|s| {
                if let Ok(borrow) = s.try_borrow() {
                    if let Some(st) = borrow.as_ref() {
                        st.app.wakeup.invalidate();
                    }
                }
            });
            let _ = RevokeDragDrop(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
