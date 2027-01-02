//! The hidden taskbar's notification area through UI Automation: the
//! promoted icons (`NotifyItemIcon`) and the taskbar's own buttons there
//! (`SystemTrayIcon`). UI Automation stays on its owning MTA thread,
//! including actions and teardown.
//!
//! UI Automation is only read, never subscribed to. While a program follows
//! any event of it, UI Automation keeps an entry for every window that opens
//! on the computer, whoever's it is, and lets none of them go until the
//! program ends: VANTA grew by about 1 MB an hour in a run that opened a
//! thousand windows an hour. A property change subscription on the taskbar
//! also crashed Muelle with heap corruption (issue #114). Windows' older
//! events say when the taskbar's icons come and go ([`super::inbox`]).
//!
//! The registry watch refreshes cached images when Explorer replaces them; it
//! is not a live NIM_MODIFY image source (issue #121). More events cannot
//! supply those pixels.
//!
//! The box of the hidden icons can be read and its icons pressed while it is
//! closed, through the window inside it.
use super::inbox::Events;
use windows::{
    core::{w, Interface, BOOL},
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
        UI::{
            Accessibility::*,
            WindowsAndMessaging::{
                AllowSetForegroundWindow, EnumChildWindows, FindWindowExW, FindWindowW,
                GetClassNameW, GetWindowRect, ASFW_ANY,
            },
        },
    },
};

pub(super) struct Client {
    automation: IUIAutomation2,
    root: Option<IUIAutomationElement>,
    /// Windows' events of the taskbar `root` is of.
    events: Option<Events>,
}
pub(super) struct Button {
    pub element: IUIAutomationElement,
    pub rect: RECT,
    pub name: String,
}
pub(super) struct SystemButton {
    pub element: IUIAutomationElement,
    pub class: String,
    pub rect: RECT,
    pub name: String,
}

impl Client {
    pub fn new() -> windows::core::Result<Self> {
        // SAFETY: Caller owns an initialized MTA; all objects remain on it.
        unsafe {
            let automation: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            automation.SetConnectionTimeout(800)?;
            automation.SetTransactionTimeout(800)?;
            automation.SetAutoSetFocus(false)?;
            Ok(Self {
                automation,
                root: None,
                events: None,
            })
        }
    }

    fn connect(&mut self) -> windows::core::Result<IUIAutomationElement> {
        if let Some(root) = &self.root {
            return Ok(root.clone());
        }
        unsafe extern "system" fn child(window: HWND, data: LPARAM) -> BOOL {
            // SAFETY: `data` is the vector `connect` lends for this synchronous
            // enumeration.
            let result = unsafe { &mut *(data.0 as *mut Vec<isize>) };
            let mut class = [0u16; 128];
            // SAFETY: Fixed capacity class-name buffer; EnumChildWindows supplies HWND.
            let len = unsafe { GetClassNameW(window, &mut class) } as usize;
            if matches!(
                String::from_utf16_lossy(&class[..len]).as_str(),
                "Windows.UI.Composition.DesktopWindowContentBridge"
                    | "Windows.UI.Input.InputSite.WindowClass"
            ) {
                result.push(window.0 as isize);
            }
            (result.len() < 8).into()
        }
        // SAFETY: Read-only traversal. The bridge exposes the real tray buttons even
        // when Shell_TrayWnd itself exposes only its legacy, empty accessibility tree.
        unsafe {
            let taskbar = FindWindowW(w!("Shell_TrayWnd"), None)?;
            let mut bridges = Vec::<isize>::new();
            let _ = EnumChildWindows(
                Some(taskbar),
                Some(child),
                LPARAM((&raw mut bridges) as isize),
            );
            if bridges.is_empty() {
                bridges.push(taskbar.0 as isize);
            }
            let condition = self.automation.CreateOrCondition(
                &self.automation.CreatePropertyCondition(
                    UIA_AutomationIdPropertyId,
                    &"SystemTrayIcon".into(),
                )?,
                &self.automation.CreatePropertyCondition(
                    UIA_AutomationIdPropertyId,
                    &"NotifyItemIcon".into(),
                )?,
            )?;
            // Shell builds can have several XAML bridges. Attach to the tray's
            // actual provider rather than keeping an empty search/task-list root.
            let root = bridges
                .into_iter()
                .find_map(|handle| {
                    let root = self.automation.ElementFromHandle(HWND(handle as _)).ok()?;
                    root.FindFirst(TreeScope_Descendants, &condition).ok()?;
                    Some(root)
                })
                .ok_or_else(|| {
                    windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
                })?;
            self.events = Some(Events::of(taskbar)?);
            self.root = Some(root.clone());
            Ok(root)
        }
    }

    pub fn buttons(&mut self) -> windows::core::Result<Vec<Button>> {
        let root = self.connect()?;
        let result = self.icons_in(&root);
        if result.is_err() {
            self.disconnect();
        }
        result
    }

    /// The icons in the hidden icons' box, in its order, open or closed;
    /// closed, they have no place.
    pub fn boxed(&self) -> windows::core::Result<Vec<Button>> {
        // SAFETY: read-only lookups of Explorer's windows, and of what the
        // one inside the box provides.
        let root = unsafe {
            let Ok(window) = FindWindowW(w!("TopLevelWindowForOverflowXamlIsland"), None) else {
                return Ok(Vec::new());
            };
            let inside = FindWindowExW(
                Some(window),
                None,
                w!("Windows.UI.Composition.DesktopWindowContentBridge"),
                None,
            )?;
            self.automation.ElementFromHandle(inside)?
        };
        self.icons_in(&root)
    }

    /// The apps' icons below `root`.
    fn icons_in(&self, root: &IUIAutomationElement) -> windows::core::Result<Vec<Button>> {
        // SAFETY: Batched property cache avoids one cross-process call per property.
        unsafe {
            let cache = self.automation.CreateCacheRequest()?;
            for property in [
                UIA_AutomationIdPropertyId,
                UIA_NamePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsEnabledPropertyId,
            ] {
                cache.AddProperty(property)?;
            }
            let condition = self
                .automation
                .CreatePropertyCondition(UIA_AutomationIdPropertyId, &"NotifyItemIcon".into())?;
            let nodes = root.FindAllBuildCache(TreeScope_Descendants, &condition, &cache)?;
            let mut buttons = Vec::new();
            for index in 0..nodes.Length()?.min(32) {
                let element = nodes.GetElement(index)?;
                if !element.CachedIsEnabled()?.as_bool() {
                    continue;
                }
                // An image alone is not an actionable notification icon.
                if element
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .is_err()
                {
                    continue;
                }
                buttons.push(Button {
                    rect: element.CachedBoundingRectangle()?,
                    name: element.CachedName()?.to_string(),
                    element,
                });
            }
            Ok(buttons)
        }
    }

    pub fn connected(&self) -> bool {
        self.root.is_some()
    }

    /// The taskbar's own buttons in its notification area: the hidden
    /// icons' arrow, the input indicator, the network, volume and battery,
    /// the clock and the show-desktop sliver. Their class says which kind
    /// each is; their names are the tooltips Windows shows for them.
    pub fn system_buttons(&mut self) -> windows::core::Result<Vec<SystemButton>> {
        let root = self.connect()?;
        // SAFETY: Batched property cache, as `buttons`.
        let result = (|| unsafe {
            let cache = self.automation.CreateCacheRequest()?;
            for property in [
                UIA_ClassNamePropertyId,
                UIA_NamePropertyId,
                UIA_BoundingRectanglePropertyId,
            ] {
                cache.AddProperty(property)?;
            }
            let condition = self
                .automation
                .CreatePropertyCondition(UIA_AutomationIdPropertyId, &"SystemTrayIcon".into())?;
            let nodes = root.FindAllBuildCache(TreeScope_Descendants, &condition, &cache)?;
            let mut buttons = Vec::new();
            for index in 0..nodes.Length()?.min(32) {
                let element = nodes.GetElement(index)?;
                buttons.push(SystemButton {
                    class: element.CachedClassName()?.to_string(),
                    rect: element.CachedBoundingRectangle()?,
                    name: element.CachedName()?.to_string(),
                    element,
                });
            }
            Ok(buttons)
        })();
        if result.is_err() {
            self.disconnect();
        }
        result
    }

    /// Presses one of the taskbar's own buttons, as a click on it does.
    pub fn press(button: &SystemButton) -> windows::core::Result<()> {
        // SAFETY: The real, currently bound button, invoked through UI
        // Automation as `invoke` does.
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            button
                .element
                .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?
                .Invoke()
        }
    }

    pub fn invoke(button: &Button, context: bool) -> windows::core::Result<()> {
        // SAFETY: Only the real, currently bound button is invoked. No fabricated
        // callback message, keyboard focus changes or Explorer memory access.
        unsafe {
            if context {
                // The click belongs to the bar, not the tray app. Electron
                // abandons its menu if SetForegroundWindow is refused (#122).
                // UIA invokes through Explorer, so let Shell hand the user's
                // temporary foreground right to the actual callback owner.
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                button
                    .element
                    .cast::<IUIAutomationElement3>()?
                    .ShowContextMenu()
            } else {
                button
                    .element
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?
                    .Invoke()
            }
        }
    }

    fn disconnect(&mut self) {
        self.events = None;
        self.root = None;
    }
}

/// Where the taskbar is.
pub(super) fn taskbar() -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: questions about a window, which may be gone; an out pointer.
    unsafe {
        let taskbar = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        GetWindowRect(taskbar, &mut rect).ok()?;
    }
    Some(rect)
}

/// Native icon bounds must match exactly one current tray button, tolerating
/// small rounding/layout shifts (e.g., Windows 11 26H2 Build 26300 reports
/// `Shell_NotifyIconGetRect` shifted 1 px left of UIA's `NotifyItemIcon`).
pub(super) fn contains(button: RECT, icon: RECT) -> bool {
    const SLOP: i64 = 4;
    if icon.right <= icon.left
        || icon.bottom <= icon.top
        || button.right <= button.left
        || button.bottom <= button.top
    {
        return false;
    }
    let bl = i64::from(button.left);
    let bt = i64::from(button.top);
    let br = i64::from(button.right);
    let bb = i64::from(button.bottom);
    let il = i64::from(icon.left);
    let it = i64::from(icon.top);
    let ir = i64::from(icon.right);
    let ib = i64::from(icon.bottom);
    let cx = il + (ir - il) / 2;
    let cy = it + (ib - it) / 2;
    bl <= cx
        && cx < br
        && bt <= cy
        && cy < bb
        && il >= bl - SLOP
        && it >= bt - SLOP
        && ir <= br + SLOP
        && ib <= bb + SLOP
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_zero_bounds_never_match_a_live_button() {
        let button = RECT {
            left: -40,
            top: -20,
            right: 20,
            bottom: 20,
        };
        assert!(!contains(button, RECT::default()));
    }
    #[test]
    fn nearby_icon_cannot_activate_another_button() {
        let button = RECT {
            left: 100,
            top: 800,
            right: 140,
            bottom: 840,
        };
        let neighbor = RECT {
            left: 140,
            top: 800,
            right: 180,
            bottom: 840,
        };
        assert!(!contains(button, neighbor));
    }
    #[test]
    fn supports_negative_monitor_coordinates_and_scaled_bounds() {
        let button = RECT {
            left: -120,
            top: -60,
            right: -80,
            bottom: 0,
        };
        let icon = RECT {
            left: -110,
            top: -40,
            right: -90,
            bottom: -20,
        };
        assert!(contains(button, icon));
    }
    #[test]
    fn tolerates_one_pixel_offset_without_matching_neighbor() {
        let first_button = RECT {
            left: 2089,
            top: 1598,
            right: 2137,
            bottom: 1670,
        };
        let second_button = RECT {
            left: 2137,
            top: 1598,
            right: 2185,
            bottom: 1670,
        };
        let first_icon = RECT {
            left: 2088,
            top: 1598,
            right: 2136,
            bottom: 1670,
        };
        let second_icon = RECT {
            left: 2136,
            top: 1598,
            right: 2184,
            bottom: 1670,
        };
        let overflow_icon = RECT {
            left: 2040,
            top: 1598,
            right: 2088,
            bottom: 1670,
        };
        let oversized_icon = RECT {
            left: 0,
            top: 1598,
            right: 2560,
            bottom: 1670,
        };
        assert!(contains(first_button, first_icon));
        assert!(!contains(second_button, first_icon));
        assert!(contains(second_button, second_icon));
        assert!(!contains(first_button, second_icon));
        assert!(!contains(first_button, overflow_icon));
        assert!(!contains(first_button, oversized_icon));
    }
}
