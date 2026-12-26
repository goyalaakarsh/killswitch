use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub enum TrayAction {
    Show,
    Refresh,
    Quit,
}

pub struct AppTray {
    _tray: TrayIcon,
    id_show: MenuId,
    id_refresh: MenuId,
    id_quit: MenuId,
}

impl AppTray {
    pub fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let menu = Menu::new();
        let show = MenuItem::new("Open Port Killer", true, None);
        let refresh = MenuItem::new("Refresh Ports", true, None);
        let quit = MenuItem::new("Quit", true, None);

        let id_show = show.id().clone();
        let id_refresh = refresh.id().clone();
        let id_quit = quit.id().clone();

        menu.append(&show)?;
        menu.append(&refresh)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&quit)?;

        let icon = build_icon()?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Port Killer")
            .with_icon(icon)
            .build()?;

        Ok(Self {
            _tray: tray,
            id_show,
            id_refresh,
            id_quit,
        })
    }

    pub fn poll(&self) -> Option<TrayAction> {
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == self.id_show {
                return Some(TrayAction::Show);
            }
            if ev.id == self.id_refresh {
                return Some(TrayAction::Refresh);
            }
            if ev.id == self.id_quit {
                return Some(TrayAction::Quit);
            }
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                return Some(TrayAction::Show);
            }
        }
        None
    }
}

/// Procedural 16x16 RGBA tray icon (rounded dark badge with coral dot/slash).
fn build_icon() -> Result<Icon, Box<dyn std::error::Error>> {
    let size = 16usize;
    let mut rgba = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            let dx = x as f32 - 7.5;
            let dy = y as f32 - 7.5;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= 7.0 {
                // Inner X/plug mark
                let on_cross = ((x as i32 - y as i32).abs() <= 1
                    || ((15 - x as i32) - y as i32).abs() <= 1)
                    && (4..=11).contains(&x)
                    && (4..=11).contains(&y);
                let (r, g, b, a) = if on_cross {
                    (255, 255, 255, 255)
                } else {
                    (220, 68, 55, 255)
                };
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = a;
            }
        }
    }
    Ok(Icon::from_rgba(rgba, size as u32, size as u32)?)
}
