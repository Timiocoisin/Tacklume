use std::sync::mpsc::{channel, sync_channel, Receiver, SyncSender};
use windows::{
    core::Interface,
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED,
        },
        UI::{
            Accessibility::{CUIAutomation8, IUIAutomation, IUIAutomation2},
            WindowsAndMessaging::{PostMessageW, WM_APP},
        },
    },
};

pub(super) const FOUND: u32 = WM_APP + 31;

#[derive(Clone, Copy)]
pub(super) struct Request {
    pub window: isize,
    pub notify: isize,
    pub point: POINT,
    pub bounds: RECT,
}

pub(super) struct Probe {
    pub requests: SyncSender<Request>,
    pub results: Receiver<(Request, Vec<RECT>)>,
}

pub(super) fn start() -> Option<Probe> {
    let (requests, pending) = sync_channel::<Request>(1);
    let (ready, results) = channel();
    std::thread::Builder::new()
        .name("Tacklume accessibility".into())
        .spawn(move || unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return;
            }
            if let Ok(ui) =
                CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            {
                if let Ok(config) = ui.cast::<IUIAutomation2>() {
                    let _ = config.SetConnectionTimeout(120);
                    let _ = config.SetTransactionTimeout(120);
                }
                while let Ok(mut request) = pending.recv() {
                    while let Ok(newest) = pending.try_recv() {
                        request = newest;
                    }
                    let path = path(&ui, request);
                    if ready.send((request, path)).is_err() {
                        break;
                    }
                    let _ = PostMessageW(
                        Some(HWND(request.notify as *mut _)),
                        FOUND,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            CoUninitialize();
        })
        .ok()?;
    Some(Probe { requests, results })
}

fn contains(rect: RECT, point: POINT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}

unsafe fn path(ui: &IUIAutomation, request: Request) -> Vec<RECT> {
    let mut path = vec![request.bounds];
    let Ok(mut current) = ui.ElementFromHandle(HWND(request.window as *mut _)) else {
        return path;
    };
    let Ok(walker) = ui.ControlViewWalker() else {
        return path;
    };
    for _ in 0..10 {
        let mut node = walker.GetFirstChildElement(&current).ok();
        let mut best = None;
        for _ in 0..32 {
            let Some(element) = node else {
                break;
            };
            if let Some(rect) = element
                .CurrentBoundingRectangle()
                .ok()
                .and_then(|rect| crate::coordinate::intersect_rect(rect, *path.last().unwrap()))
                .filter(|rect| contains(*rect, request.point))
            {
                let area = i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top);
                if best.as_ref().is_none_or(|(rank, _, _)| area < *rank) {
                    best = Some((area, rect, element.clone()));
                }
            }
            node = walker.GetNextSiblingElement(&element).ok();
        }
        let Some((_, rect, next)) = best else {
            break;
        };
        if path.last() != Some(&rect) {
            path.push(rect);
        }
        current = next;
    }
    path
}
