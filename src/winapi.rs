//! Fonctions propres à Windows : lecteurs réseau, boîtes de message, instance unique, navigateur et choix
//! d'un dossier.

use std::ffi::{OsStr, OsString};
use std::num::NonZeroIsize;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, ERROR_MORE_DATA, NO_ERROR};
use windows_sys::Win32::NetworkManagement::WNet::{WNetGetUniversalNameW, UNIVERSAL_NAME_INFOW, UNIVERSAL_NAME_INFO_LEVEL};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
    SW_SHOWNORMAL,
};

const DRIVE_REMOTE: u32 = 4;

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Chemin sur une lettre de lecteur réseau (ex. `Z:\AutoForum`) ?
pub fn is_network_drive(p: &Path) -> bool {
    let s = p.to_string_lossy();
    let b = s.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        let root = wide(OsStr::new(&format!("{}:\\", b[0] as char)));
        unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
    } else {
        false
    }
}

/// Chemin réseau complet (`\\serveur\partage\…`) d'un chemin situé sur un lecteur réseau.
pub fn to_unc(p: &Path) -> Option<PathBuf> {
    if !is_network_drive(p) {
        return None;
    }
    let path = wide(p.as_os_str());
    let mut size: u32 = 2048;
    for _ in 0..3 {
        // tampon aligné (la structure renvoyée contient un pointeur)
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let mut len = (buf.len() * 8) as u32;
        let r = unsafe { WNetGetUniversalNameW(path.as_ptr(), UNIVERSAL_NAME_INFO_LEVEL, buf.as_mut_ptr().cast(), &mut len) };
        if r == NO_ERROR {
            let info = unsafe { &*(buf.as_ptr() as *const UNIVERSAL_NAME_INFOW) };
            let ptr = info.lpUniversalName;
            if ptr.is_null() {
                return None;
            }
            let n = (0..).take_while(|&i| unsafe { *ptr.add(i) } != 0).count();
            let s = unsafe { std::slice::from_raw_parts(ptr, n) };
            let unc = PathBuf::from(OsString::from_wide(s));
            // seul un vrai chemin réseau (\\serveur\partage\…) est utile
            return unc.to_string_lossy().starts_with("\\\\").then_some(unc);
        }
        if r != ERROR_MORE_DATA {
            return None;
        }
        size = len.max(size * 2);
    }
    None
}

/// Boîte de message (erreur au démarrage, application déjà ouverte…).
pub fn message_box(title: &str, text: &str, error: bool) {
    let t = wide(OsStr::new(title));
    let m = wide(OsStr::new(text));
    let icon = if error { MB_ICONERROR } else { MB_ICONINFORMATION };
    unsafe {
        MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), MB_OK | icon | MB_SETFOREGROUND | MB_TOPMOST);
    }
}

/// Première instance de l'application pour cet utilisateur ? (le verrou reste pris jusqu'à la fin du processus)
pub fn first_instance(name: &str) -> bool {
    let w = wide(OsStr::new(name));
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, w.as_ptr());
        if h.is_null() {
            return true; // vérification impossible : on démarre quand même
        }
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Ouvre une adresse ou un dossier avec l'application par défaut (navigateur, Explorateur).
pub fn shell_open(target: &str) -> bool {
    let op = wide(OsStr::new("open"));
    let f = wide(OsStr::new(target));
    let r = unsafe {
        ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), f.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL)
    };
    r as isize > 32
}

/// Navigateur capable d'ouvrir l'interface dans sa propre fenêtre (mode « application ») : Edge, sinon Chrome.
pub fn app_browser() -> Option<PathBuf> {
    let mut cands = Vec::new();
    for (vars, rel) in [
        (["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"], r"Microsoft\Edge\Application\msedge.exe"),
        (["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"], r"Google\Chrome\Application\chrome.exe"),
    ] {
        for v in vars {
            if let Some(base) = std::env::var_os(v).filter(|b| !b.is_empty()) {
                cands.push(PathBuf::from(base).join(rel));
            }
        }
    }
    cands.into_iter().find(|p| p.is_file())
}

/// Fenêtre propriétaire de la boîte de dialogue : celle du navigateur où l'utilisateur vient de cliquer, pour que
/// la boîte s'affiche devant elle et non derrière.
struct Owner(NonZeroIsize);

impl HasWindowHandle for Owner {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(self.0))) })
    }
}

impl HasDisplayHandle for Owner {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

/// Boîte de dialogue « Choisir un dossier » (les dossiers réseau y sont accessibles).
pub fn pick_folder(initial: Option<&Path>) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().set_title("Dossier des données d'AutoForum Search");
    if let Some(p) = initial.filter(|p| p.is_dir()) {
        d = d.set_directory(p);
    }
    if let Some(h) = NonZeroIsize::new(unsafe { GetForegroundWindow() } as isize) {
        d = d.set_parent(&Owner(h));
    }
    d.pick_folder()
}
