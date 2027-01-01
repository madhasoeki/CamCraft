//! Native Windows Setup & Uninstaller wizard for CamCraft.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

#[cfg(target_os = "windows")]
mod win {
    use std::fs::{self, File};
    use std::io::{self, Read, Seek, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::mpsc::{self, Receiver};
    use std::thread;

    use anyhow::{Context, Result, anyhow, bail};
    use camcraft_core::vcam::is_camcraft_dshow_registered;
    use eframe::egui;
    use windows_sys::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, REG_DWORD, REG_SZ, RegCloseKey, RegCreateKeyW, RegDeleteTreeW,
        RegSetValueExW,
    };
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    const UNINSTALL_REG_SUBKEY: &str =
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\CamCraft";
    const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

    const PAYLOAD_FILES: &[&str] = &[
        "camcraft-gui.exe",
        "camcraft-cli.exe",
        "camcraft_vcam_dshow.dll",
        "camcraft.ico",
        "OFL-Inter.txt",
    ];
    const SIBLING_BINARIES: &[&str] = &[
        "camcraft-gui.exe",
        "camcraft-cli.exe",
        "camcraft_vcam_dshow.dll",
    ];
    const EMBEDDED_APP_ICO: &[u8] = include_bytes!("../../../../packaging/windows/camcraft.ico");
    /// License of the font inside the GUI. It has to come with every copy of the app.
    const EMBEDDED_FONT_LICENSE: &[u8] =
        include_bytes!("../../camcraft-gui/assets/fonts/OFL-Inter.txt");

    fn setup_window_icon() -> std::sync::Arc<egui::IconData> {
        std::sync::Arc::new(egui::IconData {
            rgba: include_bytes!("../../camcraft-gui/assets/icon-64.rgba").to_vec(),
            width: 64,
            height: 64,
        })
    }

    pub fn run() -> Result<()> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let invoked_as_uninstaller = std::env::current_exe()
            .ok()
            .and_then(|p| {
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("uninstall"))
            })
            .unwrap_or(false);
        let uninstall_mode =
            invoked_as_uninstaller || args.iter().any(|a| a.eq_ignore_ascii_case("--uninstall"));
        let skip_elevate = args.iter().any(|a| a.eq_ignore_ascii_case("--no-elevate"));

        if !skip_elevate && !is_elevated() {
            relaunch_elevated(&args)?;
            return Ok(());
        }

        let initial_dir = default_install_dir(uninstall_mode);
        let title = if uninstall_mode {
            format!("Uninstall CamCraft v{APP_VERSION}")
        } else {
            format!("CamCraft v{APP_VERSION} Setup")
        };

        let native_options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([520.0, 410.0])
                .with_min_inner_size([480.0, 380.0])
                .with_resizable(false)
                .with_icon(setup_window_icon()),
            ..Default::default()
        };

        eframe::run_native(
            &title,
            native_options,
            Box::new(move |cc| {
                configure_theme(&cc.egui_ctx);
                Ok(Box::new(SetupApp::new(uninstall_mode, initial_dir)))
            }),
        )
        .map_err(|e| anyhow!("failed to run CamCraft Setup window: {e}"))?;

        Ok(())
    }

    fn default_install_dir(uninstall_mode: bool) -> PathBuf {
        if uninstall_mode
            && let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            return dir.to_path_buf();
        }
        let pf = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        pf.join("CamCraft")
    }

    fn is_elevated() -> bool {
        Command::new("net")
            .arg("session")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .is_ok_and(|s| s.success())
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn relaunch_elevated(args: &[String]) -> Result<()> {
        let exe = std::env::current_exe().context("cannot resolve setup executable path")?;
        let verb = to_wide_null("runas");
        let file = to_wide_null(&exe.to_string_lossy());
        let joined_args = args
            .iter()
            .map(|a| format!("\"{}\"", a.replace('"', "\\\"")))
            .collect::<Vec<_>>()
            .join(" ");
        let params = to_wide_null(&joined_args);
        let params_ptr = if joined_args.is_empty() {
            std::ptr::null()
        } else {
            params.as_ptr()
        };

        // SAFETY: `verb`, `file`, and `params` remain alive for the synchronous `ShellExecuteW` call.
        let rc = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                params_ptr,
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        } as isize;
        if rc <= 32 {
            bail!("Administrator elevation was cancelled or failed (ShellExecuteW code {rc})");
        }
        Ok(())
    }

    fn configure_theme(ctx: &egui::Context) {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = egui::Color32::from_rgb(13, 17, 23);
        visuals.widgets.noninteractive.bg_fill = egui::Color32::from_rgb(22, 27, 34);
        visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(33, 38, 45);
        visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(48, 54, 61);
        visuals.selection.bg_fill = egui::Color32::from_rgb(37, 99, 235);
        ctx.set_visuals(visuals);
    }

    #[derive(Debug, Clone)]
    struct InstallConfig {
        install_dir: PathBuf,
        desktop_shortcut: bool,
        start_menu_shortcut: bool,
        register_vcam: bool,
    }

    #[derive(Debug, Clone)]
    enum WorkerMsg {
        Progress(String),
        Finished(Result<String, String>),
    }

    #[derive(Debug, PartialEq, Eq)]
    enum WizardPage {
        Ready,
        Working,
        DoneSuccess(String),
        DoneError(String),
    }

    struct SetupApp {
        uninstall_mode: bool,
        install_dir_text: String,
        desktop_shortcut: bool,
        start_menu_shortcut: bool,
        register_vcam: bool,
        launch_after_install: bool,
        page: WizardPage,
        status_line: String,
        rx: Option<Receiver<WorkerMsg>>,
    }

    impl SetupApp {
        fn new(uninstall_mode: bool, initial_dir: PathBuf) -> Self {
            Self {
                uninstall_mode,
                install_dir_text: initial_dir.display().to_string(),
                desktop_shortcut: true,
                start_menu_shortcut: true,
                register_vcam: true,
                launch_after_install: true,
                page: WizardPage::Ready,
                status_line: String::new(),
                rx: None,
            }
        }

        fn start_install(&mut self, ctx: &egui::Context) {
            let trimmed = self.install_dir_text.trim();
            if trimmed.is_empty() {
                self.page = WizardPage::DoneError("Install folder cannot be empty.".to_owned());
                return;
            }
            let cfg = InstallConfig {
                install_dir: PathBuf::from(trimmed),
                desktop_shortcut: self.desktop_shortcut,
                start_menu_shortcut: self.start_menu_shortcut,
                register_vcam: self.register_vcam,
            };
            let (tx, rx) = mpsc::channel();
            self.rx = Some(rx);
            self.page = WizardPage::Working;
            self.status_line = "Preparing installation...".to_owned();
            let ctx_c = ctx.clone();

            thread::spawn(move || {
                let res = perform_install(&cfg, |step| {
                    let _ = tx.send(WorkerMsg::Progress(step.to_owned()));
                    ctx_c.request_repaint();
                });
                let mapped = res.map_err(|e| format!("{e:#}"));
                let _ = tx.send(WorkerMsg::Finished(mapped));
                ctx_c.request_repaint();
            });
        }

        fn start_uninstall(&mut self, ctx: &egui::Context) {
            let install_dir = PathBuf::from(self.install_dir_text.trim());
            let (tx, rx) = mpsc::channel();
            self.rx = Some(rx);
            self.page = WizardPage::Working;
            self.status_line = "Removing CamCraft...".to_owned();
            let ctx_c = ctx.clone();

            thread::spawn(move || {
                let res = perform_uninstall(&install_dir, |step| {
                    let _ = tx.send(WorkerMsg::Progress(step.to_owned()));
                    ctx_c.request_repaint();
                });
                let mapped = res.map_err(|e| format!("{e:#}"));
                let _ = tx.send(WorkerMsg::Finished(mapped));
                ctx_c.request_repaint();
            });
        }

        fn poll_worker(&mut self) {
            let Some(ref rx) = self.rx else {
                return;
            };
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    WorkerMsg::Progress(s) => self.status_line = s,
                    WorkerMsg::Finished(Ok(summary)) => {
                        self.page = WizardPage::DoneSuccess(summary);
                    }
                    WorkerMsg::Finished(Err(err)) => {
                        self.page = WizardPage::DoneError(err);
                    }
                }
            }
        }
    }

    impl eframe::App for SetupApp {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            self.poll_worker();
            let ctx = ui.ctx().clone();

            egui::CentralPanel::default()
                .frame(egui::Frame::central_panel(ui.style()).inner_margin(egui::Margin::same(22)))
                .show(ui, |ui| {
                    ui.heading(
                        egui::RichText::new(if self.uninstall_mode {
                            format!("Uninstall CamCraft v{APP_VERSION}")
                        } else {
                            format!("CamCraft v{APP_VERSION} Setup")
                        })
                        .size(21.0)
                        .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(if self.uninstall_mode {
                            "Remove CamCraft, shortcuts, and Virtual Camera registration."
                        } else {
                            "Turn your Android phone into a low-latency PC webcam & microphone."
                        })
                        .color(egui::Color32::from_rgb(156, 163, 175)),
                    );
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(12.0);

                    match &self.page {
                        WizardPage::Ready => {
                            if self.uninstall_mode {
                                ui.label(format!("Installation folder: {}", self.install_dir_text));
                                ui.add_space(10.0);
                                ui.label(
                                    "Click Uninstall to unregister CamCraft Virtual Camera and remove all CamCraft files.",
                                );
                            } else {
                                ui.label("Install Folder:");
                                ui.add_space(4.0);
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.install_dir_text)
                                        .desired_width(f32::INFINITY),
                                );
                                ui.add_space(12.0);
                                ui.checkbox(&mut self.desktop_shortcut, "Create Desktop shortcut");
                                ui.checkbox(
                                    &mut self.start_menu_shortcut,
                                    "Create Start Menu shortcut",
                                );
                                ui.checkbox(
                                    &mut self.register_vcam,
                                    "Register CamCraft Virtual Camera (required for OBS, Zoom, Discord)",
                                );
                            }
                        }
                        WizardPage::Working => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.add_space(8.0);
                                ui.label(&self.status_line);
                            });
                        }
                        WizardPage::DoneSuccess(summary) => {
                            ui.label(
                                egui::RichText::new(if self.uninstall_mode {
                                    "Uninstallation Complete"
                                } else {
                                    "Installation Complete"
                                })
                                .color(egui::Color32::from_rgb(52, 211, 153))
                                .size(16.0)
                                .strong(),
                            );
                            ui.add_space(8.0);
                            ui.label(summary);
                            if !self.uninstall_mode {
                                ui.add_space(12.0);
                                ui.checkbox(
                                    &mut self.launch_after_install,
                                    "Launch CamCraft now",
                                );
                            }
                        }
                        WizardPage::DoneError(err) => {
                            ui.label(
                                egui::RichText::new("Operation Failed")
                                    .color(egui::Color32::from_rgb(248, 113, 113))
                                    .size(16.0)
                                    .strong(),
                            );
                            ui.add_space(8.0);
                            egui::ScrollArea::vertical()
                                .max_height(180.0)
                                .show(ui, |ui| {
                                    ui.label(err);
                                });
                        }
                    }

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
                        ui.horizontal(|ui| {
                            match &self.page {
                                WizardPage::Ready => {
                                    let btn_label = if self.uninstall_mode {
                                        "Uninstall"
                                    } else {
                                        "Install"
                                    };
                                    if ui
                                        .add_sized(
                                            [110.0, 32.0],
                                            egui::Button::new(
                                                egui::RichText::new(btn_label).strong(),
                                            )
                                            .fill(egui::Color32::from_rgb(37, 99, 235)),
                                        )
                                        .clicked()
                                    {
                                        if self.uninstall_mode {
                                            self.start_uninstall(&ctx);
                                        } else {
                                            self.start_install(&ctx);
                                        }
                                    }
                                    if ui.add_sized([90.0, 32.0], egui::Button::new("Cancel")).clicked() {
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                }
                                WizardPage::Working => {
                                    ui.add_enabled(
                                        false,
                                        egui::Button::new("Installing...").min_size([110.0, 32.0].into()),
                                    );
                                }
                                WizardPage::DoneSuccess(_) => {
                                    if ui
                                        .add_sized(
                                            [110.0, 32.0],
                                            egui::Button::new(egui::RichText::new("Finish").strong())
                                                .fill(egui::Color32::from_rgb(37, 99, 235)),
                                        )
                                        .clicked()
                                    {
                                        if !self.uninstall_mode && self.launch_after_install {
                                            let gui_exe = Path::new(self.install_dir_text.trim())
                                                .join("camcraft-gui.exe");
                                            let _ = Command::new(&gui_exe)
                                                .current_dir(self.install_dir_text.trim())
                                                .spawn();
                                        }
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                }
                                WizardPage::DoneError(_) => {
                                    if ui
                                        .add_sized([90.0, 32.0], egui::Button::new("Close"))
                                        .clicked()
                                    {
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                }
                            }
                        });
                    });
                });
        }
    }

    fn paths_refer_to_same_file(a: &Path, b: &Path) -> bool {
        if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
            return ca == cb;
        }
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }

    fn write_with_backup(dst: &Path, write_fn: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
        if dst.exists()
            && let Some(fname) = dst.file_name().and_then(|n| n.to_str())
            && let Some(parent) = dst.parent()
        {
            let old = parent.join(format!("{fname}.old"));
            let _ = fs::remove_file(&old);
            let _ = fs::rename(dst, &old);
        }
        let mut out =
            File::create(dst).with_context(|| format!("failed to write '{}'", dst.display()))?;
        write_fn(&mut out)?;
        out.flush()?;
        Ok(())
    }

    fn install_from_sibling_dir(
        sfx_path: &Path,
        dest_dir: &Path,
        stub_dest: &Path,
    ) -> Option<Result<()>> {
        let parent = sfx_path.parent()?;
        if !SIBLING_BINARIES
            .iter()
            .all(|name| parent.join(name).is_file())
        {
            return None;
        }

        Some((|| {
            fs::create_dir_all(dest_dir)?;
            for name in SIBLING_BINARIES {
                let src = parent.join(name);
                let dst = dest_dir.join(name);
                if paths_refer_to_same_file(&src, &dst) {
                    continue;
                }
                write_with_backup(&dst, |out| {
                    let mut inp = File::open(&src)
                        .with_context(|| format!("failed to open '{}'", src.display()))?;
                    io::copy(&mut inp, out)?;
                    Ok(())
                })?;
            }

            let ico_src = parent.join("camcraft.ico");
            let ico_dst = dest_dir.join("camcraft.ico");
            if ico_src.is_file() {
                if !paths_refer_to_same_file(&ico_src, &ico_dst) {
                    write_with_backup(&ico_dst, |out| {
                        let mut inp = File::open(&ico_src)?;
                        io::copy(&mut inp, out)?;
                        Ok(())
                    })?;
                }
            } else {
                write_with_backup(&ico_dst, |out| {
                    out.write_all(EMBEDDED_APP_ICO)?;
                    Ok(())
                })?;
            }
            write_with_backup(&dest_dir.join("OFL-Inter.txt"), |out| {
                out.write_all(EMBEDDED_FONT_LICENSE)?;
                Ok(())
            })?;

            if !paths_refer_to_same_file(sfx_path, stub_dest) {
                write_with_backup(stub_dest, |out| {
                    let mut inp = File::open(sfx_path)?;
                    io::copy(&mut inp, out)?;
                    Ok(())
                })?;
            }
            Ok(())
        })())
    }

    pub fn extract_sfx_payload_and_stub(
        sfx_path: &Path,
        dest_dir: &Path,
        stub_dest: &Path,
    ) -> Result<()> {
        let mut file = File::open(sfx_path)
            .with_context(|| format!("failed to open setup executable '{}'", sfx_path.display()))?;
        let mut archive = match zip::ZipArchive::new(&mut file) {
            Ok(archive) => archive,
            Err(zip_err) => {
                drop(file);
                if let Some(res) = install_from_sibling_dir(sfx_path, dest_dir, stub_dest) {
                    return res;
                }
                bail!(
                    "setup executable '{}' does not contain an embedded CamCraft installer payload and no CamCraft binaries were found beside it; run dist\\CamCraft-Setup-v{APP_VERSION}-x86_64.exe ({zip_err})",
                    sfx_path.display()
                );
            }
        };

        let payload_offset = archive.offset();
        fs::create_dir_all(dest_dir)?;

        for expected in PAYLOAD_FILES {
            let mut found = false;
            for idx in 0..archive.len() {
                let mut entry = archive.by_index(idx)?;
                if !entry.is_file() {
                    continue;
                }
                let Some(fname) = entry
                    .enclosed_name()
                    .and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_owned))
                else {
                    continue;
                };
                if fname != *expected {
                    continue;
                }

                let dst = dest_dir.join(&fname);
                write_with_backup(&dst, |out| {
                    io::copy(&mut entry, out)?;
                    Ok(())
                })?;
                found = true;
                break;
            }
            if !found {
                bail!("installer payload is missing required file '{expected}'");
            }
        }

        drop(archive);
        if payload_offset > 0 && !paths_refer_to_same_file(sfx_path, stub_dest) {
            file.rewind()?;
            let mut stub_reader = file.take(payload_offset);
            write_with_backup(stub_dest, |out| {
                io::copy(&mut stub_reader, out)?;
                Ok(())
            })?;
        }

        Ok(())
    }

    fn perform_install<F>(cfg: &InstallConfig, mut on_step: F) -> Result<String>
    where
        F: FnMut(&str),
    {
        on_step("Closing running CamCraft processes...");
        for proc_name in ["camcraft-gui.exe", "camcraft-cli.exe"] {
            let _ = Command::new("taskkill")
                .args(["/F", "/IM", proc_name])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }

        on_step("Extracting application files...");
        let current_exe = std::env::current_exe().context("cannot determine setup path")?;
        let uninstaller_path = cfg.install_dir.join("uninstall.exe");
        extract_sfx_payload_and_stub(&current_exe, &cfg.install_dir, &uninstaller_path)?;

        let mut registered_vcam = false;
        if cfg.register_vcam {
            on_step("Registering CamCraft DirectShow Virtual Camera...");
            let dll_path = cfg.install_dir.join("camcraft_vcam_dshow.dll");
            let regsvr = system_regsvr32_path();
            let status = Command::new(&regsvr)
                .args(["/s", &dll_path.to_string_lossy()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .context("failed to execute regsvr32.exe")?;
            if !status.success() {
                bail!("regsvr32.exe failed with exit code {:?}", status.code());
            }
            if !is_camcraft_dshow_registered() {
                bail!(
                    "camcraft_vcam_dshow.dll registration did not appear under DirectShow Video Input devices."
                );
            }
            registered_vcam = true;
        }

        let gui_exe = cfg.install_dir.join("camcraft-gui.exe");
        let icon_path = cfg.install_dir.join("camcraft.ico");

        if cfg.desktop_shortcut {
            on_step("Creating Desktop shortcut...");
            let lnk = desktop_shortcut_path();
            create_windows_shortcut(&lnk, &gui_exe, &cfg.install_dir, &icon_path)?;
        }

        if cfg.start_menu_shortcut {
            on_step("Creating Start Menu shortcut...");
            let lnk = start_menu_shortcut_path();
            create_windows_shortcut(&lnk, &gui_exe, &cfg.install_dir, &icon_path)?;
        }

        on_step("Writing Windows uninstall metadata...");
        write_uninstall_registry_entry(&cfg.install_dir, &uninstaller_path, &icon_path)?;

        let mut summary = format!(
            "CamCraft v{APP_VERSION} was installed to:\n{}",
            cfg.install_dir.display()
        );
        if registered_vcam {
            summary.push_str(
                "\n\nCamCraft Virtual Camera is registered and ready in OBS Studio, Zoom, Discord, and Chrome.",
            );
        }
        Ok(summary)
    }

    fn perform_uninstall<F>(install_dir: &Path, mut on_step: F) -> Result<String>
    where
        F: FnMut(&str),
    {
        on_step("Closing running CamCraft processes...");
        for proc_name in ["camcraft-gui.exe", "camcraft-cli.exe"] {
            let _ = Command::new("taskkill")
                .args(["/F", "/IM", proc_name])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }

        let dll_path = install_dir.join("camcraft_vcam_dshow.dll");
        if dll_path.exists() {
            on_step("Unregistering CamCraft Virtual Camera...");
            let _ = Command::new(system_regsvr32_path())
                .args(["/u", "/s", &dll_path.to_string_lossy()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }

        on_step("Removing shortcuts and registry entries...");
        let _ = fs::remove_file(desktop_shortcut_path());
        let sm_lnk = start_menu_shortcut_path();
        if let Some(sm_dir) = sm_lnk.parent() {
            let _ = fs::remove_dir_all(sm_dir);
        }

        let subkey_w = to_wide_null(UNINSTALL_REG_SUBKEY);
        // SAFETY: `subkey_w` is NUL-terminated UTF-16 passed to `RegDeleteTreeW`.
        unsafe {
            let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, subkey_w.as_ptr());
        }

        for file in PAYLOAD_FILES {
            let _ = fs::remove_file(install_dir.join(file));
        }

        // Schedule delayed folder cleanup after `uninstall.exe` exits.
        let dir_str = install_dir.to_string_lossy();
        let cmd_script = format!("timeout /t 2 /nobreak >nul & rmdir /s /q \"{dir_str}\"");
        let _ = Command::new("cmd")
            .args(["/C", &cmd_script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();

        Ok("CamCraft has been uninstalled from this computer.".to_owned())
    }

    fn system_regsvr32_path() -> PathBuf {
        std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("System32")
            .join("regsvr32.exe")
    }

    fn desktop_shortcut_path() -> PathBuf {
        let base = std::env::var_os("PUBLIC")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"));
        base.join("Desktop").join("CamCraft.lnk")
    }

    fn start_menu_shortcut_path() -> PathBuf {
        let base = std::env::var_os("ProgramData")
            .map(|p| {
                PathBuf::from(p)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
            })
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\Microsoft\Windows\Start Menu"));
        base.join("Programs").join("CamCraft").join("CamCraft.lnk")
    }

    fn create_windows_shortcut(
        lnk_path: &Path,
        target: &Path,
        workdir: &Path,
        icon: &Path,
    ) -> Result<()> {
        if let Some(parent) = lnk_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let ps_script = concat!(
            "$ws = New-Object -ComObject WScript.Shell; ",
            "$sc = $ws.CreateShortcut($env:CAMCRAFT_LNK_PATH); ",
            "$sc.TargetPath = $env:CAMCRAFT_TARGET; ",
            "$sc.WorkingDirectory = $env:CAMCRAFT_WORKDIR; ",
            "$sc.IconLocation = $env:CAMCRAFT_ICON; ",
            "$sc.Description = 'CamCraft Android Webcam & Mic'; ",
            "$sc.Save()"
        );
        let status = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                ps_script,
            ])
            .env("CAMCRAFT_LNK_PATH", lnk_path)
            .env("CAMCRAFT_TARGET", target)
            .env("CAMCRAFT_WORKDIR", workdir)
            .env("CAMCRAFT_ICON", icon)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .context("failed to invoke PowerShell to create shortcut")?;

        if !status.success() {
            bail!(
                "failed to create Windows shortcut '{}' (exit code {:?})",
                lnk_path.display(),
                status.code()
            );
        }
        Ok(())
    }

    fn reg_set_sz(
        hkey: windows_sys::Win32::System::Registry::HKEY,
        name: &str,
        value: &str,
    ) -> Result<()> {
        let name_w = to_wide_null(name);
        let val_w = to_wide_null(value);
        // SAFETY: `hkey` is an open registry key and `name_w`/`val_w` are NUL-terminated UTF-16 buffers.
        let rc = unsafe {
            RegSetValueExW(
                hkey,
                name_w.as_ptr(),
                0,
                REG_SZ,
                val_w.as_ptr().cast(),
                (val_w.len() * 2) as u32,
            )
        };
        if rc != 0 {
            bail!("RegSetValueExW({name}) failed with Win32 error {rc}");
        }
        Ok(())
    }

    fn reg_set_dword(
        hkey: windows_sys::Win32::System::Registry::HKEY,
        name: &str,
        value: u32,
    ) -> Result<()> {
        let name_w = to_wide_null(name);
        // SAFETY: `hkey` is an open registry key and `value` points to 4 valid bytes.
        let rc = unsafe {
            RegSetValueExW(
                hkey,
                name_w.as_ptr(),
                0,
                REG_DWORD,
                (&raw const value).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        if rc != 0 {
            bail!("RegSetValueExW({name}) failed with Win32 error {rc}");
        }
        Ok(())
    }

    pub fn build_uninstall_command(uninstaller_path: &Path) -> String {
        format!("\"{}\" --uninstall", uninstaller_path.display())
    }

    fn write_uninstall_registry_entry(
        install_dir: &Path,
        uninstaller_path: &Path,
        icon_path: &Path,
    ) -> Result<()> {
        let subkey_w = to_wide_null(UNINSTALL_REG_SUBKEY);
        let mut hkey = std::ptr::null_mut();
        // SAFETY: `subkey_w` is NUL-terminated UTF-16; `hkey` is closed right after writing values.
        let rc = unsafe { RegCreateKeyW(HKEY_LOCAL_MACHINE, subkey_w.as_ptr(), &raw mut hkey) };
        if rc != 0 || hkey.is_null() {
            bail!("RegCreateKeyW failed with Win32 error {rc}");
        }

        let res = (|| {
            reg_set_sz(hkey, "DisplayName", "CamCraft")?;
            reg_set_sz(hkey, "DisplayVersion", APP_VERSION)?;
            reg_set_sz(hkey, "Publisher", "ArtCraft")?;
            reg_set_sz(hkey, "InstallLocation", &install_dir.to_string_lossy())?;
            reg_set_sz(hkey, "DisplayIcon", &icon_path.to_string_lossy())?;
            reg_set_sz(
                hkey,
                "UninstallString",
                &build_uninstall_command(uninstaller_path),
            )?;
            reg_set_dword(hkey, "NoModify", 1)?;
            reg_set_dword(hkey, "NoRepair", 1)?;
            Ok(())
        })();

        // SAFETY: `hkey` was opened by `RegCreateKeyW`.
        unsafe {
            RegCloseKey(hkey);
        }
        res
    }

    #[cfg(test)]
    mod tests {
        use std::time::{SystemTime, UNIX_EPOCH};

        use super::*;
        use zip::write::SimpleFileOptions;

        fn temp_test_dir(prefix: &str) -> PathBuf {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            dir
        }

        #[test]
        fn extract_sfx_payload_writes_all_files_and_strips_payload_from_uninstaller() {
            let root = temp_test_dir("camcraft-setup-sfx");
            let sfx_path = root.join("CamCraft-Setup-test.exe");
            let install_dir = root.join("install");
            let stub_out = install_dir.join("uninstall.exe");

            let mut fake_pe_stub = vec![0x90u8; 128 * 1024];
            fake_pe_stub[..2].copy_from_slice(b"MZ");
            let zip_buf = {
                let mut cursor = std::io::Cursor::new(Vec::new());
                {
                    let mut zw = zip::ZipWriter::new(&mut cursor);
                    let opts = SimpleFileOptions::default();
                    for name in PAYLOAD_FILES {
                        zw.start_file(*name, opts).unwrap();
                        zw.write_all(format!("payload-of-{name}").as_bytes())
                            .unwrap();
                    }
                    zw.finish().unwrap();
                }
                cursor.into_inner()
            };

            {
                let mut f = File::create(&sfx_path).unwrap();
                f.write_all(&fake_pe_stub).unwrap();
                f.write_all(&zip_buf).unwrap();
            }

            extract_sfx_payload_and_stub(&sfx_path, &install_dir, &stub_out).unwrap();

            assert_eq!(fs::read(&stub_out).unwrap(), fake_pe_stub);
            for name in PAYLOAD_FILES {
                let expected = format!("payload-of-{name}").into_bytes();
                assert_eq!(fs::read(install_dir.join(name)).unwrap(), expected);
            }

            let _ = fs::remove_dir_all(&root);
        }

        #[test]
        fn extract_sfx_falls_back_to_sibling_binaries_for_raw_stub() {
            let root = temp_test_dir("camcraft-setup-sibling");
            let release_dir = root.join("release");
            let install_dir = root.join("install");
            fs::create_dir_all(&release_dir).unwrap();

            let raw_stub = release_dir.join("camcraft-setup.exe");
            let stub_bytes = b"MZ-RAW-STUB-NO-ZIP";
            fs::write(&raw_stub, stub_bytes).unwrap();
            for name in SIBLING_BINARIES {
                fs::write(release_dir.join(name), format!("binary-of-{name}")).unwrap();
            }

            let stub_out = install_dir.join("uninstall.exe");
            extract_sfx_payload_and_stub(&raw_stub, &install_dir, &stub_out).unwrap();

            assert_eq!(fs::read(&stub_out).unwrap(), stub_bytes);
            for name in SIBLING_BINARIES {
                assert_eq!(
                    fs::read(install_dir.join(name)).unwrap(),
                    format!("binary-of-{name}").as_bytes()
                );
            }
            assert_eq!(
                fs::read(install_dir.join("camcraft.ico")).unwrap(),
                EMBEDDED_APP_ICO
            );
            assert_eq!(
                fs::read(install_dir.join("OFL-Inter.txt")).unwrap(),
                EMBEDDED_FONT_LICENSE
            );

            let _ = fs::remove_dir_all(&root);
        }

        #[test]
        fn extract_sfx_validates_built_dist_installer_when_present() {
            let dist_exe = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
                "../../../dist/CamCraft-Setup-v{APP_VERSION}-x86_64.exe"
            ));
            if !dist_exe.is_file() {
                eprintln!(
                    "skipping dist installer check; '{}' not found",
                    dist_exe.display()
                );
                return;
            }

            let root = temp_test_dir("camcraft-setup-dist");
            let install_dir = root.join("install");
            let stub_out = install_dir.join("uninstall.exe");
            extract_sfx_payload_and_stub(&dist_exe, &install_dir, &stub_out).unwrap();

            for name in PAYLOAD_FILES {
                let meta = fs::metadata(install_dir.join(name)).unwrap();
                assert!(meta.len() > 0, "{name} should be non-empty");
            }
            let uninst_bytes = fs::read(&stub_out).unwrap();
            assert!(uninst_bytes.starts_with(b"MZ"), "stub must start with MZ");
            let dist_len = fs::metadata(&dist_exe).unwrap().len();
            assert!(
                (uninst_bytes.len() as u64) < dist_len,
                "uninstaller stub ({}) must be smaller than SFX ({dist_len})",
                uninst_bytes.len()
            );

            let _ = fs::remove_dir_all(&root);
        }

        #[test]
        fn build_uninstall_command_quotes_path_cleanly() {
            let cmd =
                build_uninstall_command(Path::new(r"C:\Program Files\CamCraft\uninstall.exe"));
            assert_eq!(
                cmd,
                r#""C:\Program Files\CamCraft\uninstall.exe" --uninstall"#
            );
        }
    }
}

#[cfg(target_os = "windows")]
fn main() -> anyhow::Result<()> {
    win::run()
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("camcraft-setup is only supported on Windows.");
}
