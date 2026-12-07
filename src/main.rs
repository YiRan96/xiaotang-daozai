#![cfg_attr(windows, windows_subsystem = "windows")]
//! Windows 外壳：无边框透明窗口 + 托盘 + 系统数据，界面全部交给 `daozai::app::App`。

use eframe::egui::{self, Color32, Pos2};
use daozai::app::{self, App, Cmd, Env, Options};
use daozai::smtc;
#[cfg(windows)]
use daozai::messenger::{self,OpenError,TaskbarEvent};
use daozai::poll_clock::PollClock;
use std::time::{Duration, Instant};

mod diagnostics;
mod graphics;

struct Shell {
    app: App,
    t0: Instant,
    interaction_interval: Duration,
    #[cfg(windows)]
    frame_at: Instant,
    #[cfg(windows)]
    had_interactive_capture: bool,
    /// 兼容渲染上一次请求读回画面的时刻（无输入的持续动画按约 30 帧/秒读回）。
    #[cfg(windows)]
    readback_at: Option<Instant>,
    #[cfg(windows)]
    was_interactive_transition: bool,
    #[cfg(windows)]
    layered_capture_bounds: egui::Rect,
    media: smtc::Shared,
    seek_rx: Option<(&'static str,std::sync::mpsc::Receiver<bool>)>,
    media_control:Option<smtc::ControlWorker>,
    music_volume_rx:Option<(String,std::sync::mpsc::Receiver<bool>)>,
    _resource_monitor:Option<daozai::resources::Monitor>,
    resource_at:PollClock,
    guard_notified:bool,
    /// 兼容渲染（DX12）的显卡与内存检查：岛换到别的显卡驱动的屏幕、或内存失控时重启岛仔。
    #[cfg(windows)]
    renderer_watch:RendererWatch,
    media_enabled: smtc::Poller,
    /// 刚点过播放控制或音量时，短时间内按最快频率采样，让按钮状态及时回显。
    media_fast_until: Option<Instant>,
    placed: bool,
    placement_at: PollClock,
    placement_scale: f32,
    #[cfg(windows)]
    placed_bounds: Option<daozai::display_layout::Bounds>,
    #[cfg(windows)]
    horizontal_width: f32,
    /// 上次定位时的目标屏幕、水平位置与 OLED 像素偏移；变化后立即重新定位，不等下一次轮询。
    placement_key: (String, i32, daozai::model::Dock, bool, (i32, i32)),
    /// OLED 像素偏移当前实际使用的位移；展开、拖拽、隐藏时保持不变。
    #[cfg(windows)]
    oled_shift: (i32, i32),
    win_x: f32,
    sys: (Option<u8>, bool, PollClock),
    #[cfg(windows)]
    system_state: daozai::system::Snapshot,
    #[cfg(windows)]
    system_ready: bool,
    #[cfg(windows)]
    system_rx: std::sync::mpsc::Receiver<daozai::system::Observation>,
    input_state:daozai::input::Monitor,
    #[cfg(windows)]
    input_keys:Option<daozai::input::Shortcuts>,
    #[cfg(windows)]
    incoming: Option<daozai::system::Notifications>,
    #[cfg(windows)]
    messengers:messenger::Runtime,
    #[cfg(windows)]
    unread_at:PollClock,
    #[cfg(windows)]
    opening_messenger:Option<(app::Unread,Instant)>,
    /// 后台线程正在唤起消息客户端。
    #[cfg(windows)]
    tray_opening:Option<(app::Unread,std::sync::mpsc::Receiver<Result<messenger::Target,OpenError>>)>,
    #[cfg(windows)]
    hidden: bool,
    /// 毛玻璃皮肤的背景亮度采样（仅毛玻璃皮肤运行）。
    #[cfg(windows)]
    backdrop: Option<daozai::backdrop::Sampler>,
    #[cfg(windows)]
    native: Option<daozai::native::Window>,
    #[cfg(all(windows, feature = "sdk-material"))]
    material: Option<daozai::material::Runtime>,
    #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
    material_debug: bool,
    #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
    material_requested_id: Option<String>,
    #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
    material_source: Option<String>,
    #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
    material_failed: bool,
    #[cfg(windows)]
    tray: Option<daozai::tray::Tray>,
    #[cfg(windows)]
    autostart: (daozai::model::AutostartState, PollClock),
    /// v0.5.4：蓝牙音频设备（后台线程推送）与音量回声的静默窗口。
    #[cfg(windows)]
    bt_rx: Option<daozai::bt::Service>,
    bt: Vec<daozai::bt::Device>,
    bt_ready: bool,
    #[cfg(windows)]
    receiver_rx: Option<daozai::bt::Service>,
    receivers: Vec<daozai::bt::Device>,
    volume_quiet: PollClock,
    /// v0.5.5：邮件收信服务（工作线程），以及上次同步给它的账号/开关快照。
    /// 邮箱模块开启时才存在；关闭后收信与整理线程随之退出。
    mail: Option<daozai::mail::Service>,
    mail_sig: Option<(bool, u32, Vec<daozai::mail::Account>)>,
    /// v0.5.6：日程（CalDAV）服务与上次下发的配置。
    /// 日程模块开启时才存在。
    cal: Option<daozai::calendar::Service>,
    cal_sig: Option<(Vec<daozai::calendar::Config>, bool)>,
    /// 置物架模块开启且记录剪贴板时才监听系统剪贴板。
    clipboard_watch: Option<daozai::clipboard::Watcher>,
    quota: daozai::quota::Service,
    quota_sig: Option<(bool,Vec<daozai::quota::Account>)>,
    quota_at: PollClock,
}

fn module_off() -> &'static str { daozai::tr!("该功能已在「页面管理」中关闭", "This feature is disabled in Pages") }

impl Shell {
    /// 按模块开关启停后台服务：关闭的模块不保留任何线程，重新开启时从头对齐配置。
    fn reconcile_modules(&mut self,ctx:&egui::Context){
        let mail_on=self.app.module_on(app::MAIL_PAGE);
        if mail_on!=self.mail.is_some() {self.mail=mail_on.then(daozai::mail::Service::start);self.mail_sig=None;}
        let cal_on=self.app.module_on(app::CALENDAR_PAGE);
        if cal_on!=self.cal.is_some() {self.cal=cal_on.then(daozai::calendar::Service::start);self.cal_sig=None;}
        let clipboard_on=self.app.clipboard_active();
        if clipboard_on!=self.clipboard_watch.is_some() {
            self.clipboard_watch=if clipboard_on {let ctx=ctx.clone();daozai::clipboard::watch(self.app.clipboard.clone(),move||ctx.request_repaint())}else{None};
        }
    }

    #[cfg(windows)]
    fn confirm_messenger_open(&mut self,unread:app::Unread)->bool{
        if app::Messenger::OFFICE.contains(&unread.source)
            && unsafe{windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize}!=unread.window{return false;}
        let foreground=self.messengers.foreground(&[unread.source]);
        if !self.app.confirm_messenger_open(unread,foreground){return false;}
        messenger::windows::trace(format!("唤起 {} 账号 {}：已在前台",unread.source.name(),unread.pid));
        self.messengers.viewed_client(unread.source,unread.pid);
        true
    }

    #[cfg(windows)]
    fn clear_exited_messengers(&mut self,ctx:&egui::Context){
        for unread in self.messengers.exited(&self.app.pending_messengers){
            messenger::windows::trace(format!("清除已退出的{}提醒 账号 {}",unread.source.name(),unread.pid));
            if self.tray_opening.as_ref().is_some_and(|(target,_)|*target==unread) || self.opening_messenger.is_some_and(|(target,_)|target==unread){
                self.app.messenger_unavailable(daozai::tr!("{} 账号已退出", "{} has closed";unread.source.name()));
            }
            self.app.discard_unread(unread);
            ctx.request_repaint();
        }
        self.unread_at=PollClock::now();
    }

    #[cfg(windows)]
    fn sync_capture_exclusion(app: &mut App, window: Option<&mut daozai::native::Window>) -> bool {
        #[cfg(feature = "sdk-material")]
        if app.material_capture_forced {
            app.capture_exclusion_request = None;
            return false;
        }
        let was_enabled = app.settings.exclude_from_capture;
        let requested = app.capture_exclusion_request.take();
        let desired = requested.unwrap_or(was_enabled);
        let error = match window {
            Some(window) => window.take_capture_exclusion_error().or_else(|| {
                requested.and_then(|enabled| {
                    window.set_capture_exclusion(enabled);
                    window.take_capture_exclusion_error()
                })
            }),
            None => desired.then(|| daozai::tr!("当前窗口无法应用截图和录屏隐藏。", "This window could not be excluded from screenshots and recordings.").into()),
        };
        let applied = desired && error.is_none();
        if was_enabled != applied {
            app.settings.exclude_from_capture = applied;
            app.settings.save();
        }
        let failed = error.is_some();
        if failed {
            if was_enabled && !app.settings_open {
                app.say(daozai::tr!("截图和录屏隐藏未生效", "Could not exclude Daozai from screen capture"));
            }
            app.capture_exclusion_error = error;
        }
        requested.is_some() || failed
    }

    #[cfg(all(windows, feature = "sdk-material"))]
    fn restore_capture_preference(app: &mut App, window: Option<&mut daozai::native::Window>) {
        app.material_capture_forced = false;
        if let Some(window) = window {
            window.restore_capture_exclusion(app.settings.exclude_from_capture);
            app.capture_exclusion_error = window.take_capture_exclusion_error();
        }
    }

    #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
    fn reconcile_material(&mut self, ctx: &egui::Context, state: Option<&eframe::egui_wgpu::RenderState>) {
        use daozai::material::{Options, Runtime};

        if self.material_debug { return; }
        let spec = self.app.material_spec();
        let id = spec.as_ref().map(|spec| spec.id);
        let changed = id != self.material_requested_id.as_deref();
        if changed {
            self.material_requested_id = id.map(str::to_owned);
            self.material_failed = false;
        }
        // 通用设置的兼容渲染开关在重启时切换后端，期间沿用当前已加载的材质。
        let Some(spec) = spec.filter(|spec| self.app.settings.render_compat
            || self.app.material_active_id.as_deref() == Some(spec.id)) else {
            if self.material.take().is_some() {
                self.app.material_active_id = None;
                self.material_source = None;
                Self::restore_capture_preference(&mut self.app, self.native.as_mut());
                request_material_restart(&mut self.app, ctx, false);
            }
            return;
        };
        if self.material_failed { return; }
        let options = Options::from(&spec);
        if self.app.material_active_id.as_deref() == Some(spec.id)
            && self.material_source.as_deref() == Some(spec.source)
        {
            if let Some(material) = &mut self.material {
                material.set_options(options);
                return;
            }
        }
        let Some((_, state)) = self.native.as_ref().filter(|w| w.material_window().is_some()).zip(state) else {
            if changed {
                request_material_restart(&mut self.app, ctx, false);
            }
            return;
        };
        match Runtime::load(state, spec.source, options) {
            Ok(runtime) => {
                self.material_source = Some(spec.source.to_owned());
                self.app.material_active_id = Some(spec.id.to_owned());
                self.material = Some(runtime);
            }
            Err(error) => {
                self.material = None;
                self.app.material_active_id = None;
                self.material_source = None;
                self.material_failed = true;
                Self::restore_capture_preference(&mut self.app, self.native.as_mut());
                disable_material(&mut self.app, ctx, error, true);
            }
        }
    }

    /// 先拉起新进程（它会等本进程退出），再像托盘「退出」一样摘图标后结束。拉起失败时返回 false。
    fn restart_app(&mut self)->bool {
        let args:&[&str]=if profiling_island(){&["--sdk-profile-island"]}else{&[]};
        if !diagnostics::spawn_replacement_with_args(args){return false;}
        self.app.save_window_before_exit();
        #[cfg(windows)] if let Some(tray)=&self.tray {tray.exit_process();}
        std::process::exit(0);
    }

    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        diagnostics::graphics(cc);
        let running_compat=cc.wgpu_render_state.is_some();
        daozai::renderer::set_compat_dx12(cc.wgpu_render_state.as_ref().is_some_and(|state|state.adapter.get_info().backend==eframe::wgpu::Backend::Dx12));
        diagnostics::startup("加载本地配置");
        let mut app = App::new(&cc.egui_ctx, Options::default());
        #[cfg(all(windows, feature = "sdk-material"))]
        let material_debug = daozai::material::debug_requested();
        app.render_compat_running=running_compat;
        #[cfg(feature="record")] let quota_demo=std::env::var("DAOZAI_QUOTA_DEMO").is_ok();
        #[cfg(not(feature="record"))] let quota_demo=false;
        diagnostics::startup("迁移配置");
        if !quota_demo{app.migrate_merged_switches();}
        diagnostics::startup("启动剪贴板记录");
        if std::env::args().any(|arg|arg=="--settings"){app.open_settings();}
        if std::env::args().any(|arg|arg=="--calendar"){app.open_calendar(None);}
        #[cfg(feature="record")]
        if std::env::var("DAOZAI_MAIL_DEMO").is_ok(){app.mail_demo();}
        #[cfg(feature="record")]
        if std::env::var("DAOZAI_CAL_DEMO").is_ok(){app.calendar_demo();}
        #[cfg(feature="record")]
        if let Ok(mode)=std::env::var("DAOZAI_QUOTA_DEMO"){app.quota_demo(&mode);}
        diagnostics::startup("初始化媒体和托盘");
        let media = smtc::shared();
        let media_enabled=smtc::spawn_poller(media.clone(),cc.egui_ctx.clone());
        media_enabled.store(app.settings.visible_pages[0],std::sync::atomic::Ordering::Relaxed);
        #[cfg(windows)]
        let tray = if profiling_island(){None}else{app.start_tray(daozai::tray::State {
            pet: app.settings.pet,
            minimal: app.settings.minimal,
        })};
        diagnostics::startup("初始化通知监听");
        #[cfg(windows)]
        app.start_plugin_notices(&cc.egui_ctx);
        #[cfg(windows)]
        let incoming=if app.settings.read_notifications {match daozai::system::connect_with_settings(cc.egui_ctx.clone(),&app.settings){Ok(rx)=>Some(rx),Err(e)=>{app.listener_status=daozai::tr!("Windows 无法读取通知：{}", "Could not read Windows notifications: {}";e.code());None}}}else{None};
        // 音频、网络与输入法查询由后台完成，避免首帧等待系统服务。
        diagnostics::startup("创建后台采样与窗口");
        let initial_input=None;
        #[cfg(windows)] let system_state=daozai::system::Snapshot::default();
        #[cfg(windows)] let system_rx=daozai::system::observe(cc.egui_ctx.clone(),system_state.clone(),initial_input);
        // 岛体大小只作用于主窗口，在首帧之前生效，避免启动时先按 100% 闪一下。
        #[cfg(windows)] eframe::set_root_viewport_scale(app.settings.island_scale());
        #[cfg(windows)]
        let native = {
            let mut window = daozai::native::Window::new(cc);
            #[cfg(feature = "sdk-material")]
            let material_window = window.as_ref().and_then(daozai::native::Window::material_window).is_some();
            #[cfg(not(feature = "sdk-material"))]
            let material_window = false;
            if !material_window {
                if app.settings.exclude_from_capture {
                    app.capture_exclusion_request = Some(true);
                }
                Self::sync_capture_exclusion(&mut app, window.as_mut());
            }
            window
        };
        #[cfg(all(windows, feature = "sdk-material"))]
        if let Some(error) = daozai::material::take_startup_failure() {
            #[cfg(feature = "sdk-js")]
            if !material_debug {
                persist_material_failure(&mut app);
            }
            app.alert("材质加载失败", error, 0, false);
        } else if daozai::material::falling_back() {
            app.say(daozai::tr!("材质加载失败，已恢复普通绘制", "Material failed to load. Standard rendering restored."));
        } else {
            #[cfg(feature = "sdk-js")]
            if !material_debug
                && app.settings.render_compat
                && app.material_spec().is_some()
                && native.as_ref().and_then(daozai::native::Window::material_window).is_none()
            {
                let error = daozai::tr!("无法使用 Direct3D 12 透明交换链，已恢复普通绘制", "Direct3D 12 transparency is unavailable. Standard rendering restored.");
                daozai::material::Runtime::report_failure(error);
                persist_material_failure(&mut app);
                app.alert("材质加载失败", error, 0, false);
            }
        }
        #[cfg(all(windows, feature = "sdk-material"))]
        let material = native.as_ref()
            .filter(|window| material_debug && window.material_window().is_some())
            .zip(cc.wgpu_render_state.as_ref())
            .and_then(|(_, state)| {
                match daozai::material::Runtime::debug(state) {
                    Ok(runtime) => Some(runtime),
                    Err(error) => {
                        disable_material(&mut app, &cc.egui_ctx, error, false);
                        None
                    }
                }
            });
        #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
        let material_requested_id = app.material_spec().map(|spec| spec.id.to_owned());
        Self {
            app,
            t0: Instant::now(),
            interaction_interval: daozai::display_layout::DEFAULT_INTERACTION_INTERVAL,
            #[cfg(windows)]
            frame_at: Instant::now(),
            #[cfg(windows)]
            had_interactive_capture: false,
            #[cfg(windows)]
            readback_at: None,
            #[cfg(windows)]
            was_interactive_transition: false,
            #[cfg(windows)]
            layered_capture_bounds: egui::Rect::NOTHING,
            media,
            seek_rx: None,
            media_control:None,
            music_volume_rx:None,
            _resource_monitor:daozai::resources::Monitor::start(daozai::model::config_dir().join("diagnostics")),
            resource_at:PollClock::default(),
            #[cfg(windows)]
            renderer_watch:RendererWatch::new(),
            guard_notified:false,
            media_enabled,
            media_fast_until: None,
            placed: false,
            placement_at: PollClock::default(),
            placement_scale: 0.0,
            #[cfg(windows)] placed_bounds:None,
            #[cfg(windows)] horizontal_width:app::WIN_W,
            placement_key: (String::new(), 0, daozai::model::Dock::Top, true, (0, 0)),
            #[cfg(windows)]
            oled_shift: (0, 0),
            win_x: 0.0,
            sys: (None, false, PollClock::default()),
            #[cfg(windows)]
            system_state,
            #[cfg(windows)] system_ready:false,
            #[cfg(windows)] system_rx,
            input_state:daozai::input::Monitor::new(initial_input),
            #[cfg(windows)] input_keys:daozai::input::Shortcuts::start(),
            #[cfg(windows)] incoming,
            #[cfg(windows)] messengers:Default::default(),
            #[cfg(windows)] unread_at:PollClock::default(),
            #[cfg(windows)] opening_messenger:None,
            #[cfg(windows)] tray_opening:None,
            #[cfg(windows)] hidden:false,
            #[cfg(windows)] backdrop:None,
            #[cfg(windows)]
            native,
            #[cfg(all(windows, feature = "sdk-material"))]
            material,
            #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
            material_debug,
            #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
            material_requested_id,
            #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
            material_source: None,
            #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
            material_failed: false,
            #[cfg(windows)]
            tray,
            #[cfg(windows)]
            autostart: Default::default(),
            #[cfg(windows)]
            bt_rx: None,
            bt: Vec::new(),
            bt_ready: false,
            #[cfg(windows)]
            receiver_rx: None,
            receivers: Vec::new(),
            volume_quiet: PollClock::default(),
            mail: None,
            mail_sig: None,
            cal: None,
            cal_sig: None,
            clipboard_watch: None,
            quota: daozai::quota::Service::start(), quota_sig: None, quota_at: PollClock::default(),
        }
    }

    #[cfg(windows)]
    fn poll_tray(&mut self) {
        use daozai::tray::{self, Event};
        let events = self.tray.as_ref().map(|t| t.poll()).unwrap_or_default();
        for e in events {
            match e {
                Event::OpenSettings=>self.app.open_settings(),
                Event::OpenCalendar=>self.app.open_calendar(None),
                Event::TogglePet => {
                    self.app.set_pet(!self.app.settings.pet);
                    self.app.say(if self.app.settings.pet { daozai::tr!("吉祥物已打开", "Mascot enabled") } else { daozai::tr!("吉祥物已关闭", "Mascot disabled") });
                }
                Event::ToggleMinimal => {
                    self.app.set_minimal(!self.app.settings.minimal);
                    self.app.say(if self.app.settings.minimal { daozai::tr!("极简刘海已打开", "Minimal notch enabled") } else { daozai::tr!("极简刘海已关闭", "Minimal notch disabled") });
                }
                Event::SetAutostart(on) => self.set_autostart(on),
            }
        }
        if let Some(t) = &self.tray {
            t.sync(tray::State {
                pet: self.app.settings.pet,
                minimal: self.app.settings.minimal,
            });
        }
    }

    #[cfg(windows)]
    fn set_autostart(&mut self, on: bool) {
        use daozai::model::AutostartState;
        let result = daozai::tray::set_autostart(on);
        let status = daozai::tray::autostart_status();
        self.autostart = (status, PollClock::now());
        if let Err(error) = result {
            self.app.say(error);
            return;
        }
        let message = match (on, status) {
            (true, AutostartState::DisabledByWindows) => {
                if open_path(std::path::Path::new("ms-settings:startupapps")).is_ok() {
                    daozai::tr!("请在 Windows「启动应用」中启用岛仔", "Enable Daozai in Windows Startup apps")
                } else {
                    daozai::tr!("请在任务管理器的「启动应用」中启用岛仔", "Enable Daozai in Task Manager's Startup apps")
                }
            }
            (true, AutostartState::On) => daozai::tr!("已设为开机启动", "Starts with Windows"),
            (false, AutostartState::Off) => daozai::tr!("已取消开机启动", "Launch at startup disabled"),
            _ => daozai::tr!("无法确认开机启动状态", "Could not verify startup status"),
        };
        self.app.say(message);
    }

    #[cfg(windows)]
    fn next_horizontal_width(&self, scale: f32) -> f32 {
        let available = self.placed_bounds.map_or(app::WIN_W, |bounds| {
            ((bounds.right - bounds.left) as f32 / scale).floor().max(app::WIN_W)
        });
        let wanted = self.app.requested_horizontal_width().max(self.horizontal_width);
        // 预留一小段余量，常驻数值更新时不必反复调整原生窗口。
        ((wanted / 64.0).ceil() * 64.0).min(available)
    }

    fn env(&mut self, ctx: &egui::Context) -> Env {
        if let Some((source,rx))=&self.music_volume_rx {
            if let Ok(success)=rx.try_recv() {
                if !success && self.media.lock().is_ok_and(|media|media.source==*source) {
                    self.app.say(daozai::tr!("音乐应用音量暂不可调，请稍后重试", "Music app volume is unavailable. Try again shortly."));
                }
                self.music_volume_rx=None;
            }
        }
        let (clock, today, date) = local_now();
        // 电量变化很慢，每 5 秒读一次就够
        if self.sys.2.ready(Duration::from_secs(5)) {
            let (b, c) = read_power();
            if self.app.settings.show_battery && self.sys.0.is_some() && self.sys.1!=c && self.app.settings.system_hud {self.app.alert(if c {"电源已连接"}else{"已切换电池供电"},b.map(|v|daozai::tr!("当前电量 {v}%", "Battery {v}%";)).unwrap_or_else(||daozai::tr!("桌面电源状态已更新", "Power status changed").into()),5,false);}
            if self.app.settings.show_battery && b.is_some_and(|v|v<=20) && !c && self.sys.0.is_some_and(|v|v>20) {self.app.alert("电量偏低",daozai::tr!("剩余 {}% · 请连接电源", "{}% left · Connect to power";b.unwrap()),5,true);}
            self.sys = (b, c, PollClock::now());
        }
        let ppp = ctx.pixels_per_point();
        let origin = ctx.input(|i| i.viewport().outer_rect).map(|r| r.min).unwrap_or(Pos2::new(self.win_x, 0.0));
        #[cfg(windows)]
        let origin=self.native.as_ref().and_then(|w|w.logical_origin(ppp)).unwrap_or(origin);
        let desktop_cursor=desktop_cursor();
        let cursor=desktop_cursor.map(|(x,y)|Pos2::new(x as f32/ppp-origin.x,y as f32/ppp-origin.y));
        #[cfg(windows)]
        let cursor = cursor.filter(|_| !self.native.as_ref().is_some_and(|w| w.holding_through_strip()));
        // 所在屏幕换算到窗口逻辑坐标，供通知详情等浮层避开屏幕边缘。
        #[cfg(windows)]
        let screen=self.placed_bounds.map(|b|{
            egui::Rect::from_min_max(Pos2::new(b.left as f32/ppp-origin.x,b.top as f32/ppp-origin.y),Pos2::new(b.right as f32/ppp-origin.x,b.bottom as f32/ppp-origin.y))
        });
        #[cfg(not(windows))]
        let screen=None;
        #[cfg(windows)]
        let (backdrop,glass_blur)=(self.backdrop.as_ref().and_then(|b|b.color()),self.native.as_ref().is_some_and(|w|w.blur_active()));
        #[cfg(not(windows))]
        let (backdrop,glass_blur)=(None,false);
        #[cfg(windows)]
        let screen_locked=daozai::system::screen_locked();
        #[cfg(not(windows))]
        let screen_locked=false;
        Env {
            t: self.t0.elapsed().as_secs_f64(),
            interaction_interval: self.interaction_interval,
            clock,
            today,
            date,
            battery: self.sys.0,
            charging: self.sys.1,
            network: Some(self.system_state.network),
            cursor,
            desktop_cursor,
            primary_down:{
                #[cfg(windows)] {self.app.dragging_position().then(||unsafe {
                    use windows::Win32::UI::{Input::KeyboardAndMouse::{GetAsyncKeyState,VK_LBUTTON,VK_RBUTTON},WindowsAndMessaging::{GetSystemMetrics,SM_SWAPBUTTON}};
                    let key=if GetSystemMetrics(SM_SWAPBUTTON)!=0 {VK_RBUTTON}else{VK_LBUTTON};
                    GetAsyncKeyState(key.0 as i32)<0
                })}
                #[cfg(not(windows))] {None}
            },
            cancel_position_drag:{
                #[cfg(windows)] {self.app.dragging_position() && unsafe {
                    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState,VK_ESCAPE};
                    GetAsyncKeyState(VK_ESCAPE.0 as i32)<0
                }}
                #[cfg(not(windows))] {false}
            },
            idle_seconds: {
                #[cfg(windows)] {Some(daozai::system::idle_seconds())}
                #[cfg(not(windows))] {None}
            },
            screen_locked,
            recording: false,
            fullscreen_hidden: {
                #[cfg(windows)] {self.hidden}
                #[cfg(not(windows))] {false}
            },
            browser_at_top: {
                #[cfg(windows)] {if self.app.settings.browser_minimal {self.native.as_mut().and_then(|native|native.browser_at_top(&self.app.settings))}else{None}}
                #[cfg(not(windows))] {None}
            },
            media: self.media.lock().map(|m| m.clone()).unwrap_or_default(),
            volume: self.system_state.volume,
            bt: self.bt.clone(),
            bt_ready: self.bt_ready,
            receivers: self.receivers.clone(),
            screen,
            backdrop,
            glass_blur,
            opaque_surface: {
                #[cfg(windows)] {self.native.as_ref().is_some_and(|w|w.opaque_surface())}
                #[cfg(not(windows))] {false}
            },
            #[cfg(all(windows, feature = "sdk-material"))]
            material_active: self.material.is_some() && self.placed && !self.hidden && !screen_locked,
            #[cfg(all(windows, feature = "sdk-material"))]
            material_appearance: self.material.as_ref().map_or_else(Default::default, daozai::material::Runtime::appearance),
        }
    }
}

impl eframe::App for Shell {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    #[cfg(windows)]
    fn raw_input_hook(&mut self, ctx:&egui::Context, input:&mut egui::RawInput) {
        if input.viewport_id != egui::ViewportId::ROOT {return;}
        self.poll_tray();
        input.predicted_dt=self.interaction_interval.as_secs_f32();
        if self.native.is_none() {return;}
        let size=if self.app.settings.dock.is_side() {
            egui::vec2(daozai::side_dock::SIDE_W,daozai::side_dock::SIDE_H)
        } else {
            let width = self.next_horizontal_width(ctx.pixels_per_point());
            if self.horizontal_width != width {
                self.horizontal_width = width;
                self.placement_at = PollClock::default();
            }
            egui::vec2(width + app::CANVAS_W - app::WIN_W, app::WIN_H)
        };
        input.screen_rect=Some(egui::Rect::from_min_size(Pos2::ZERO,size));
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let update_start=Instant::now();
        #[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
        self.reconcile_material(ctx, _frame.wgpu_render_state());
        #[cfg(windows)]
        self.app.poll_plugin_notices();
        daozai::resources::FRAMES.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        let frame_start=Instant::now();
        let mut marks:Vec<(&str,Duration)>=Vec::with_capacity(10);
        macro_rules! mark {($name:expr)=>{marks.push(($name,frame_start.elapsed()));}}
        if self.resource_at.ready(Duration::from_secs(30)){
            let (count,bytes)={let textures=ctx.tex_manager();let textures=textures.read();(textures.num_allocated(),textures.allocated().map(|(_,info)|info.bytes_used()).sum())};
            daozai::resources::TEXTURES.store(count,std::sync::atomic::Ordering::Relaxed);
            daozai::resources::TEXTURE_BYTES.store(bytes,std::sync::atomic::Ordering::Relaxed);
            daozai::resources::GALLEYS.store(ctx.fonts(|fonts|fonts.num_galleys_in_cache()),std::sync::atomic::Ordering::Relaxed);
            if let Some(report)=_frame.wgpu_render_state().and_then(|state|state.device.generate_allocator_report()) {
                let values=[report.total_allocated_bytes as usize,report.total_reserved_bytes as usize,report.allocations.len(),report.blocks.len()];
                for (slot,value) in daozai::resources::GPU_ALLOCATOR.iter().zip(values) {slot.store(value,std::sync::atomic::Ordering::Relaxed);}
            }
            #[cfg(windows)]
            if let Some(usage)=_frame.wgpu_render_state().and_then(|state|dxgi_memory_usage(&state.adapter)) {
                for (slot,value) in daozai::resources::GPU_SEGMENTS.iter().zip(usage) {slot.store(value,std::sync::atomic::Ordering::Relaxed);}
            }
            self.resource_at=PollClock::now();
        }
        let music_on=self.app.module_on(app::MUSIC_PAGE);
        let guarded=daozai::resources::GUARD.tripped();
        #[cfg(windows)]
        if let Some(state)=_frame.wgpu_render_state() {
            if let Some(reason)=self.renderer_watch.check(state,guarded) {
                diagnostics::note_renderer_restart(&reason);
                self.restart_app();
            }
        }
        if music_on && guarded && !self.guard_notified {
            // 资源保护熔断：停止音乐会话轮询（含封面、网易云日志）与歌词查询，保住用户电脑，重启后恢复。
            self.guard_notified=true;self.app.opts.fetch_lyrics=false;
            self.app.alert("岛仔已暂停音乐功能",daozai::tr!("检测到资源占用异常，已暂停读取音乐信息和歌词。重启岛仔即可恢复；诊断记录在数据目录的 diagnostics 文件夹。", "High resource usage detected. Restart Daozai to resume music and lyrics. Details are in the diagnostics folder."),0,false);
        }
        self.media_enabled.store(music_on && !guarded,std::sync::atomic::Ordering::Relaxed);
        if !music_on {
            self.seek_rx=None;
            self.music_volume_rx=None;
            self.media_fast_until=None;
        }
        if self.media_fast_until.is_some_and(|until|Instant::now()>=until){self.media_fast_until=None;}
        self.media_enabled.set_interval(if self.media_fast_until.is_some(){smtc::POLL_FAST}else{self.app.media_poll_interval()});
        // 设置里改了岛体大小：下一帧起主窗口按新倍率栅格化，定位逻辑随像素比变化同步调整画布。
        #[cfg(windows)] eframe::set_root_viewport_scale(self.app.settings.island_scale());
        #[cfg(windows)]
        let foreground_changed=self.native.as_mut().is_some_and(|window|window.take_foreground_change());
        #[cfg(windows)]
        if foreground_changed {
            // 切到别的程序：收起，并在光标离开前不再自动展开
            self.app.foreground_changed(ctx);
        }
        #[cfg(windows)]
        let offset=self.app.placement_offset();
        #[cfg(windows)]
        let shift=self.oled_shift;
        // 拖动时位置不取整，按万分之一比例比较，窗口逐帧平滑跟随。
        #[cfg(windows)]
        let display_changed=self.native.as_ref().is_some_and(|w|w.take_display_change());
        #[cfg(windows)]
        if display_changed {
            daozai::display_layout::invalidate_refresh_rates();
            self.placement_at=PollClock::default();
        }
        #[cfg(windows)]
        let placement_key=(self.app.settings.display_id.clone(),(offset*10000.0).round() as i32,self.app.settings.dock,self.app.settings.avoids_top_bar(),shift);
        #[cfg(windows)]
        let refresh=self.placement_at.ready(Duration::from_secs(1));
        #[cfg(windows)]
        if refresh || self.placement_key.0!=placement_key.0 {
            self.placement_at=PollClock::now();
            self.app.displays=daozai::display_layout::connected();
        }
        #[cfg(windows)]
        let display=daozai::display_layout::selected(&self.app.displays,&self.app.settings.display_id);
        #[cfg(windows)]
        {
            let period=display.map_or(daozai::display_layout::DEFAULT_INTERACTION_INTERVAL,|d|d.interaction_interval());
            let capture_start=_frame.interactive_frame_start;
            let previous_capture=std::mem::replace(&mut self.had_interactive_capture,capture_start.is_some());
            // 截图回包立即交付；换屏后从新屏幕的第一帧开始计时。
            let reset=display_changed || self.placement_key.0!=placement_key.0 || self.interaction_interval!=period
                || previous_capture && capture_start.is_none();
            self.interaction_interval=period;
            let target=self.frame_at+period;
            let actual=if let Some(start)=capture_start {
                start
            } else {
                let wait=if reset {Duration::ZERO} else {target.saturating_duration_since(Instant::now())};
                if !wait.is_zero(){std::thread::sleep(wait);}
                Instant::now()
            };
            self.frame_at=paced_frame_start(target,actual,period,reset);
        }
        mark!("帧间隔等待");
        #[cfg(windows)]
        let bounds=display.map(|d|d.dock_bounds(self.app.settings.dock,self.app.settings.avoids_top_bar(),self.app.settings.bottom_over_taskbar));
        #[cfg(windows)]
        if self.app.settings.dock==daozai::model::Dock::Bottom && !self.app.settings.bottom_over_taskbar
            && display.is_some_and(|d|d.auto_bottom!=0) && !self.hidden {
            ctx.request_repaint_after(Duration::from_millis(32));
        }
        #[cfg(windows)]
        if !self.placed || refresh || self.placed_bounds!=bounds || self.placement_scale!=ctx.pixels_per_point() || self.placement_key!=placement_key {
            self.placement_scale=ctx.pixels_per_point();
            let moving_display=self.placed && (self.app.dragging_position() || self.placement_key.0!=placement_key.0);
            self.placement_key=placement_key;
            let scale=display.filter(|_|moving_display).map_or(self.placement_scale,|d|d.scale(self.app.settings.island_scale()*ctx.zoom_factor()));
            if bounds.is_some_and(|b|self.native.as_mut().is_some_and(|w|w.place_on_display(scale,b,offset,self.app.settings.dock,shift,self.horizontal_width))) {
                self.placed_bounds=bounds;
                if !self.placed {
                    diagnostics::startup("目标屏幕物理坐标定位完成，已请求显示");
                    self.placed=true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                }
            } else if self.t0.elapsed()>=Duration::from_secs(2) {
                // Do not leave a hidden startup window forever when monitor discovery fails.
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            }
        }
        mark!("定位");
        #[cfg(not(windows))]
        if !self.placed {
            if let Some(mon)=ctx.input(|i|i.viewport().monitor_size) {
                self.placed=true;self.win_x=((mon.x-app::WIN_W)/2.0).round();
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(self.win_x,0.0)));
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            }
        }
        #[cfg(windows)]
        {
            while let Ok(observation)=self.system_rx.try_recv(){
                #[cfg(feature="sdk-js")]
                self.app.set_plugin_input_state(observation.plugin_input_state);
                let next=observation.input;
                let manual=next.is_some_and(|state|self.input_keys.as_ref().is_some_and(|keys|keys.allows(state.context)));
                if let Some(label)=self.input_state.observe(next,manual){
                    if let Some(keys)=&self.input_keys{keys.clear();}
                    if self.app.settings.system_hud{self.app.alert("键盘输入语言",label,5,false);}
                }
                let new=observation.system;
                // 切换输出设备时，系统会恢复该设备的音量；等待它稳定后再提示调节。
                if new.audio_endpoint!=self.system_state.audio_endpoint {self.volume_quiet=PollClock::now();}
                if self.system_ready && self.app.settings.system_hud {
                    for (title,body) in new.changes(&self.system_state) {
                        // 拖动音量条刚改过音量时，系统回声不再单独弹一条。
                        if title=="系统音量" && !self.volume_quiet.ready(Duration::from_millis(900)) { continue; }
                        self.app.alert(title,body,5,false);
                    }
                }
                self.system_state=new;
                self.system_ready=true;
            }
            let island = daozai::display_layout::selected(&self.app.displays,&self.app.settings.display_id).map(|d|d.bounds);
            self.hidden = daozai::system::fullscreen(foreground_changed)
                .is_some_and(|active| active.hides_island(&self.app.settings, island, self.app.dragging_position()));
            // 毛玻璃：在岛体左右两侧和画布底边（都在窗口区域之外）取样，估计岛背后的明暗。
            if self.app.effective_skin().is_glass() && !self.hidden {
                let sampler=self.backdrop.get_or_insert_with(daozai::backdrop::Sampler::start);
                let ppp=ctx.pixels_per_point();
                if let Some(origin)=self.native.as_ref().and_then(|w|w.logical_origin(ppp)) {
                    let points=self.app.backdrop_points(self.horizontal_width);
                    sampler.set_points(points.iter().map(|&(x,y)|(((origin.x+x)*ppp).round() as i32,((origin.y+y)*ppp).round() as i32)).collect());
                }
            } else {
                self.backdrop=None;
            }
            mark!("系统状态与取样");
            let wireless_on=self.app.module_on(app::BLUETOOTH_PAGE);
            if self.app.settings.bluetooth_notifications || wireless_on {
                if self.bt_rx.is_none() {self.bt_rx=Some(daozai::bt::spawn(self.app.wireless_compat_store()));}
            } else {
                self.bt_rx=None;
                self.bt.clear();
                self.bt_ready=false;
            }
            if let Some(service)=&self.bt_rx {
                service.set_airpods_active(wireless_on);
                while let Ok(found)=service.rx.try_recv(){ self.bt=found; self.bt_ready=true; }
            }
            if wireless_on {
                let service=self.receiver_rx.get_or_insert_with(||{
                    let ctx=ctx.clone();
                    daozai::bt::spawn_receivers(self.app.wireless_compat_store(),move||ctx.request_repaint())
                });
                while let Ok(found)=service.rx.try_recv(){self.receivers=found;}
            } else {
                self.receiver_rx=None;
                self.receivers.clear();
            }
            mark!("蓝牙与无线");
            let previous_pending=self.app.pending_messengers.clone();
            for event in self.messengers.poll_taskbar(ctx,&self.app.settings){match event{
                TaskbarEvent::Status(client,status)=>self.app.set_messenger_status(client,status),
                TaskbarEvent::Message(unread,target)=>{
                    if let Some(unread)=self.messengers.register_taskbar(unread,target){self.app.receive_messenger_reminder(unread);}
                }
            }}
            if let Some(rx)=&self.incoming {
                rx.taskbar_settings(&self.app.settings);
                while let Ok(event)=rx.try_recv(){match event {
                    daozai::system::Incoming::Revoked=>{self.app.settings.read_notifications=false;self.app.settings.save();},
                    daozai::system::Incoming::Status(s)=>self.app.listener_status=s,
                    daozai::system::Incoming::Message(a,id,b,target)=>{
                        if target.is_some_and(|target|self.messengers.track(target)==Err(OpenError::Exited)){continue;}
                        self.app.receive_notification_from(a,id,b,target.map(|target|target.unread));
                    }
                }}
            }
            let unread_changed=self.app.pending_messengers!=previous_pending;
            let unread_poll_due=self.unread_at.ready(Duration::from_secs(1));
            if unread_changed || unread_poll_due{
                self.clear_exited_messengers(ctx);
            }
            if !self.app.pending_messengers.is_empty(){ctx.request_repaint_after(Duration::from_secs(1));}
            let sources=messenger_foreground_sources(&self.app.pending_messengers,
                foreground_changed || self.app.pending_messengers!=previous_pending,unread_poll_due);
            if !sources.is_empty(){
                match self.messengers.foreground(&sources){
                    Some((source,pid))=>{
                        if self.app.pending_messengers.iter().any(|u|u.viewed_by(source,pid)){
                            messenger::windows::trace(format!("岛上清除 {} 账号 {pid}（前台切换={foreground_changed}）",source.name()));
                            self.messengers.viewed_client(source,pid);
                            self.app.viewed_client(source,pid);
                        }
                    }
                    None=>if foreground_changed{messenger::windows::trace(format!("前台切换但不是消息客户端主窗口：{}；岛上未读 {:?}",messenger::windows::describe_foreground(),self.app.pending_messengers.iter().map(|u|(u.source.name(),u.pid)).collect::<Vec<_>>()));},
                }
            }
            if self.tray_opening.as_ref().is_some_and(|(unread,_)|!self.app.pending_messengers.contains(unread)){
                self.tray_opening=None;
            }
            if let Some((unread,rx))=&self.tray_opening {
                let unread=*unread;
                match rx.try_recv(){
                    Ok(Ok(opened))=>{
                        self.tray_opening=None;
                        if opened.unread!=unread && self.messengers.replace_opened(unread,opened).is_err(){
                            self.app.reveal_messenger_notice(unread);
                            self.app.messenger_unavailable(OpenError::Unavailable.message(unread.source));
                        }else{
                            if opened.unread!=unread{self.app.receive_messenger_reminder(opened.unread);}
                            if !self.confirm_messenger_open(opened.unread){
                                self.opening_messenger=Some((opened.unread,Instant::now()));
                                ctx.request_repaint_after(Duration::from_secs(4));
                            }
                        }
                    }
                    Ok(Err(error))=>{
                        self.tray_opening=None;
                        if error==OpenError::Exited{self.app.discard_unread(unread);}
                        else if unread.source.adapter().dismiss_unread{self.app.reveal_messenger_notice(unread);}
                        self.app.messenger_unavailable(error.message(unread.source));
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected)=>{
                        messenger::windows::trace(format!("唤起 {} 账号 {}：唤起线程异常结束，未返回结果",unread.source.name(),unread.pid));
                        self.tray_opening=None;self.app.messenger_unavailable(daozai::tr!("{} 暂时无法响应，请重试", "{} is unavailable. Try again.";unread.source.name()));
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty)=>{}
                }
            }
            if let Some((unread,started))=self.opening_messenger {
                if !self.app.pending_messengers.contains(&unread){self.opening_messenger=None;}
                else if started.elapsed()>=Duration::from_secs(4){
                    self.opening_messenger=None;
                    if !self.confirm_messenger_open(unread){
                        messenger::windows::trace(format!("唤起 {} 账号 {}：等待原窗口到前台超时（前台是 {}）",unread.source.name(),unread.pid,messenger::windows::describe_foreground()));
                        self.app.messenger_unavailable(daozai::tr!("{}尚未切到前台，可点图标重试", "{} did not come to the foreground. Click the icon to retry.";unread.source.name()));
                    }
                }
            }
        }
        if let Some((message,rx))=&self.seek_rx {
            if let Some(success)=match rx.try_recv(){Ok(success)=>Some(success),Err(std::sync::mpsc::TryRecvError::Disconnected)=>Some(false),Err(_)=>None}{
                let message=*message;
                self.seek_rx=None;
                if !success{self.app.say(message);}
            }
        }
        mark!("消息客户端");
        let env = self.env(ctx);
        mark!("环境");
        #[cfg(windows)]
        if self.native.as_ref().is_some_and(|w|w.page_scroll_cancelled()) {self.app.cancel_page_scroll();}
        self.reconcile_modules(ctx);
        mark!("模块对齐");
        // v0.5.5 邮件：开关 / 间隔 / 账号清单变了就重新对齐收信线程，再把事件交给界面。
        // 每帧只比较不复制，确有变化时才复制账号清单。
        if let Some(mail)=&self.mail {
            let (mail_enabled,mail_interval)=(self.app.mail_active(),self.app.settings.mail_interval);
            if !self.mail_sig.as_ref().is_some_and(|known|(known.0,known.1)==(mail_enabled,mail_interval) && known.2.as_slice()==self.app.mail_accounts()){
                let sig=(mail_enabled,mail_interval,self.app.mail_accounts().to_vec());
                let accounts:&[daozai::mail::Account]=if sig.0{ &sig.2 }else{ &[] };
                mail.sync(accounts,sig.1);
                self.mail_sig=Some(sig);
            }
            while let Some(ev)=mail.try_recv(){self.app.mail_event(ev);}
        }
        // 日程连接或自动同步开关变化时下发给工作线程。
        // 录制/截图演示用的是假账号，别让真服务去连（会立刻失败、把状态改成红色）。
        #[cfg(feature="record")]
        let cal_demo=std::env::var("DAOZAI_CAL_DEMO").is_ok();
        #[cfg(not(feature="record"))]
        let cal_demo=false;
        if let Some(service)=&self.cal {
            let auto_sync=self.app.settings.calendar_auto_sync;
            let cal_same=self.cal_sig.as_ref().is_some_and(|(known,known_sync)|*known_sync==auto_sync && if cal_demo{known.is_empty()}else{self.app.calendar_configs_match(known)});
            if !cal_same{
                let cal=if cal_demo{Vec::new()}else{self.app.calendar_configs()};
                service.configure(cal.clone(),auto_sync);
                self.cal_sig=Some((cal,auto_sync));
            }
            while let Some(ev)=service.try_recv(){self.app.calendar_event(ev);}
        }
        #[cfg(feature="record")] let quota_demo=std::env::var("DAOZAI_QUOTA_DEMO").is_ok();
        #[cfg(not(feature="record"))] let quota_demo=false;
        if !quota_demo {
            let (active,config)=(self.app.quota_active(),self.app.quota_config());
            if !self.quota_sig.as_ref().is_some_and(|known|quota_sig_matches(known,active,config)) || self.quota_at.ready(Duration::from_secs(180)){
                let sig=quota_sig(active,config);
                let accounts:Vec<_>=sig.1.iter().filter(|a|sig.0 && a.enabled).cloned().collect();
                if self.quota.refresh(accounts.clone()){self.app.quota_pending(&accounts);self.quota_sig=Some(sig);self.quota_at=PollClock::now();}
            }
            while let Some(ev)=self.quota.try_recv(self.app.quota_config()){self.app.quota_event(ev);}
        }
        mark!("邮件日程额度");
        let mut out = None;
        let pre_cost=frame_start.elapsed();
        let pre_parts={let mut last=Duration::ZERO;marks.iter().filter_map(|(name,at)|{let part=at.saturating_sub(last);last=*at;(part>=Duration::from_micros(500)).then(||format!("{name} {:.1}",part.as_secs_f64()*1000.0))}).collect::<Vec<_>>().join("、")};
        #[cfg(all(windows, feature = "sdk-material"))]
        if !env.material_active {
            if let Some(material) = &mut self.material { material.suspend(); }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                // 左右停靠时画布是竖向的 SIDE_W × SIDE_H。
                #[cfg(windows)]
                let width = self.horizontal_width;
                #[cfg(not(windows))]
                let width = app::WIN_W;
                let size=if self.app.settings.dock.is_side() {egui::vec2(daozai::side_dock::SIDE_W,daozai::side_dock::SIDE_H)} else {egui::vec2(width,app::WIN_H)};
                let win = egui::Rect::from_min_size(ui.max_rect().min,size);
                let mut draw = || self.app.frame(ui, win, &env);
                #[cfg(all(windows, feature = "sdk-material"))]
                if let Some(material) = self.material.as_mut().filter(|_| env.material_active) {
                    out = Some(material.draw(draw));
                    return;
                }
                out = Some(draw());
            });
        let Some(out) = out else { return };
        #[cfg(windows)]
        if !self.app.settings.dock.is_side() && self.next_horizontal_width(ctx.pixels_per_point()) != self.horizontal_width {
            ctx.request_repaint();
        }
        let draw_cost=frame_start.elapsed()-pre_cost;
        #[allow(unused_mut)]
        let mut native_cost=Duration::ZERO;
        #[allow(unused_mut)]
        let mut readback_trace = ([0_usize; 2], Duration::ZERO, false);
        #[cfg(windows)]
        let mut window_timings=None;
        #[cfg(all(windows, feature = "sdk-material"))]
        let mut out = out;
        #[cfg(windows)]
        // 页面自己驱动的动画（天气日出日落、性能详情、翻页后的页面缓动）靠 egui 立即重绘推进，
        // 兼容渲染下也按交互帧交付。插件状态页已经在 FrameOut 标记画布动画，截图回调的重绘只负责交付。
        let page_animating = self.app.render_compat_running && out.expanded
            && !self.app.is_plugin_status_page() && ctx.requested_repaint_last_pass();
        #[cfg(windows)]
        let interactive_transition = !self.hidden && (out.interactive_transition || page_animating);
        #[cfg(windows)]
        let visual_interval=if page_animating || !out.animating {self.interaction_interval} else {out.repaint_after.max(self.interaction_interval)};
        #[cfg(windows)]
        let last_transition_frame = std::mem::replace(&mut self.was_interactive_transition,interactive_transition);

        #[cfg(windows)]
        {
            // 先处理本帧输入和动画，再决定是否移动，避免悬停或按下的首帧仍使用旧状态。
            let hovering=env.cursor.is_some_and(|p|out.hit.contains(p)||out.notice_hit.is_some_and(|r|r.contains(p)));
            let shift=if !self.app.settings.oled_shift {(0,0)}
                else if !self.hidden && !hovering && self.app.oled_shift_idle(ctx) {
                    ctx.request_repaint_after(daozai::oled_shift::until_next_step(self.t0.elapsed()));
                    let target=daozai::oled_shift::shift(true,self.app.settings.dock,self.t0.elapsed());
                    daozai::oled_shift::toward(self.oled_shift,target)
                } else {self.oled_shift};
            if shift!=self.oled_shift {
                self.oled_shift=shift;
                let display=daozai::display_layout::selected(&self.app.displays,&self.app.settings.display_id);
                if display.is_some_and(|d|self.native.as_mut().is_some_and(|w|w.place_on_display(ctx.pixels_per_point(),d.dock_bounds(self.app.settings.dock,self.app.settings.avoids_top_bar(),self.app.settings.bottom_over_taskbar),self.app.placement_offset(),self.app.settings.dock,shift,self.horizontal_width))) {
                    self.placement_key.4=shift;
                }
                ctx.request_repaint();
            }
        }

        #[cfg(windows)]
        if let Some(native) = &mut self.native {
            if ctx.output(|out|out.num_completed_passes==0) {
                native.begin_crop_frame(_frame.root_gl_front_ready);
            }
            // 兼容渲染：读回的画面交给分层窗口，边缘保留抗锯齿。画面变化（或有其他输入）时才请求下一次读回，
            // 读回完成本身触发的那一帧若画面没变就停下，静止时不会一直空转。
            if native.wants_frames() {
                let (shot,other_input)=ctx.input(|i|(
                    i.events.iter().rev().find_map(|e| match e {
                        egui::Event::Screenshot { image, user_data, .. } => {
                            let region = user_data.data.as_ref()
                                .and_then(|data| data.downcast_ref::<eframe::egui_wgpu::capture::ReadbackRegion>())
                                .copied();
                            Some((image.clone(), region))
                        }
                        _ => None,
                    }),
                    i.events.iter().any(|e|!matches!(e,egui::Event::Screenshot{..})),
                ));
                let result = shot.as_ref().and_then(|(image, region)| {
                    let start = Instant::now();
                    let result = native.present_readback(image.size, image.as_raw(), *region);
                    readback_trace = (image.size, start.elapsed(), result == Some(true));
                    result
                });
                let retry_full = shot.is_some() && result.is_none();
                let startup_capture=(!self.hidden && native.waiting_for_first_layered_frame())
                    .then(||self.frame_at+self.interaction_interval);
                // 若首张截图没产生回调，也继续尝试，直到正常交接或走轮廓回退。
                if let Some(deadline)=startup_capture {schedule_repaint(ctx,deadline.saturating_duration_since(Instant::now()));}
                // 动画刚停稳时也交付最后一帧，避免最终位置延迟到下一次闲置刷新。
                let capture_transition=interactive_transition || (last_transition_frame && !self.hidden);
                if !capture_transition {
                    self.layered_capture_bounds = egui::Rect::NOTHING;
                }
                let interactive=other_input || capture_transition || startup_capture.is_some() || out.plugin_action_changed;
                if result != Some(false) || interactive {
                    // 输入结束后，短暂的切换过渡仍需逐帧交付。
                    let now=Instant::now();
                    // 循环画布的下一次采样交给事件循环，等待期间仍可立即响应输入。
                    let wait=if capture_transition {
                        transition_readback_wait(self.readback_at,now,self.interaction_interval,visual_interval,
                            other_input || retry_full || startup_capture.is_some() || !interactive_transition || out.plugin_action_changed)
                    } else {daozai::layered::readback_delay(self.readback_at,now,interactive,out.repaint_after)};
                    match wait {
                        None=>{
                            self.readback_at=Some(now);
                            let data=if let Some(deadline)=startup_capture {
                                egui::UserData::new(eframe::InteractiveCapture { deadline, region: None })
                            } else if capture_transition && self.app.render_compat_running {
                                let region = native.layered_readback_surface().filter(|_| !retry_full).and_then(|surface| {
                                    self.layered_capture_bounds = self.layered_capture_bounds.union(ctx.paint_bounds()).union(out.region);
                                    daozai::layered::readback_region(surface, self.layered_capture_bounds, ctx.pixels_per_point())
                                });
                                egui::UserData::new(eframe::InteractiveCapture {
                                    // 已取的帧在下个刷新周期交付，低频内容的取帧间隔单独控制。
                                    deadline: self.frame_at + self.interaction_interval,
                                    region,
                                })
                            } else {Default::default()};
                            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(data));
                        }
                        Some(wait)=>schedule_repaint(ctx,wait),
                    }
                }
            }
            let r = |r: egui::Rect| (r.left(), r.top(), r.width(), r.height());
            // 保留主窗口的事件循环，避免全屏隐藏后设置窗口无法关闭或重新打开。
            let region=if self.hidden {(0.0,0.0,0.0,0.0)} else {r(out.region)};
            let interactive = !self.hidden;
            let hit=if !interactive || out.click_through && out.notice_hit.is_none() {(0.0,0.0,0.0,0.0)} else {r(out.hit)};
            let ppp=ctx.pixels_per_point();
            let glass=if self.hidden {None}else{out.glass.as_deref()};
            #[cfg(all(windows, feature = "sdk-material"))]
            let glass=glass.filter(|_| self.material.is_none());
            // 系统模糊要铺满整块轮廓，开着时不收紧窗口外框。
            let tight=(!self.hidden && native.supports_compact_bounds() && !out.blur
                && !self.app.settings.minimal && !out.click_through).then(||{
                let painted=ctx.paint_bounds();
                if painted.is_positive() {
                    painted.expand(2.0/ppp).union(out.hit).union(out.notice_hit.unwrap_or(egui::Rect::NOTHING)).intersect(out.region)
                } else {out.region}
            });
            native.request_crop(tight,out.geometry_transitioning);
            let native_start=Instant::now();
            let (wait,timings) = native.update(
                region, hit,
                out.notice_hit.filter(|_| interactive).map(r),
                out.file_drop_zone.filter(|_| interactive).map(r),
                glass, out.blur, ppp, out.editing && interactive, interactive && out.expanded,
                out.resident_clip.as_deref().filter(|_| !self.hidden),
            );
            let repaint_start=Instant::now();
            if let Some(wait)=wait {
                ctx.request_repaint_after(wait);
            }
            let pill_hover=(interactive && out.resident_clip.is_some()
                && self.app.settings.island_shape==daozai::model::IslandShape::Pill).then_some(out.hit);
            let outside_hover_cursor=env.desktop_cursor.filter(|_| interactive && out.watch_outside_hover);
            let hover_start=Instant::now();
            native.watch_outside_hover(pill_hover,outside_hover_cursor,ppp,self.app.settings.dock);
            let now=Instant::now();
            native_cost=now-native_start;
            window_timings=Some((timings,hover_start-repaint_start,now-hover_start));
            _frame.root_window_offset=native.paint_offset();
            native.set_page_scroll_area(out.page_scroll_area.filter(|_| interactive && out.expanded),ppp);
            if !self.hidden && self.app.settings.dock==daozai::model::Dock::Top {
                let on_top=self.app.settings.avoid_top_bar && self.app.settings.top_bar_on_top;
                if let Some(display)=daozai::display_layout::selected(&self.app.displays,&self.app.settings.display_id)
                    .filter(|_|on_top || out.top_bar_notice.is_some()) {
                    let notice=out.top_bar_notice.filter(|_|!on_top).map(|rect|(rect,ppp));
                    native.keep_above_top_bar(display.bounds,notice);
                }
            }
            // 压在任务栏上的岛体：任务栏被激活或岛体展开后重新抬到置顶层顶端。
            if !self.hidden && self.app.settings.dock==daozai::model::Dock::Bottom
                && self.app.settings.bottom_over_taskbar && (foreground_changed || out.expanded) {
                native.raise_above_taskbar();
            }
        }
        #[cfg(all(windows, feature = "sdk-material"))]
        if let Some((material, window)) = self.material.as_mut().zip(self.native.as_mut()) {
            // 原生定位、裁剪及样式更新完毕后，再确认截图排除和采样位置。
            match material.finish(ctx, window, &mut out, env.t, env.desktop_cursor, env.interaction_interval) {
                Ok(delay) => {
                    self.app.material_capture_forced |= material.capture_ready();
                    if let Some(delay) = delay { schedule_repaint(ctx, delay); }
                }
                Err(error) => {
                    self.material = None;
                    let installed = self.app.material_active_id.take().is_some();
                    #[cfg(feature = "sdk-js")]
                    if installed {
                        self.material_source = None;
                        self.material_failed = true;
                    }
                    Self::restore_capture_preference(&mut self.app, self.native.as_mut());
                    disable_material(&mut self.app, ctx, error, installed);
                }
            }
        }
        for cmd in out.cmds {
            match cmd {
                Cmd::Media(t) => {
                    if !self.app.module_on(app::MUSIC_PAGE) {continue;}
                    self.media_fast_until=Some(Instant::now()+Duration::from_secs(3));self.media_enabled.set_interval(smtc::POLL_FAST);
                    let source=self.media.lock().map(|media|media.source.clone()).unwrap_or_default();
                    let message=if source.eq_ignore_ascii_case("cloudmusic.exe"){daozai::tr!("网易云暂未适配进度跳转，请在客户端调整", "Seek in the NetEase Cloud Music app")}
                        else if source.eq_ignore_ascii_case("bodian_pc.exe"){daozai::tr!("波点音乐暂未适配进度跳转，请在客户端调整", "Seek in the BoDian Music app")}
                        else if source.eq_ignore_ascii_case("kwmusic.exe"){daozai::tr!("酷我音乐暂未适配进度跳转，请在客户端调整", "Seek in the Kuwo Music app")}
                        else{daozai::tr!("播放器未完成跳转，请打开客户端后重试", "Could not seek. Open your music app and try again.")};
                    if self.media_control.is_none(){self.media_control=smtc::ControlWorker::start(ctx.clone());}
                    match self.media_control.as_ref().ok_or(()).and_then(|worker|worker.submit(t,source)){
                        Ok(Some(rx))=>self.seek_rx=Some((message,rx)),Ok(None)=>{},Err(())=>self.app.say(daozai::tr!("播放器正在响应，请稍后重试", "The music app is busy. Try again shortly.")),
                    }
                }
                Cmd::MusicVolume(command,source)=>{
                    if !self.app.module_on(app::MUSIC_PAGE) {continue;}
                    self.media_fast_until=Some(Instant::now()+Duration::from_secs(3));self.media_enabled.set_interval(smtc::POLL_FAST);
                    if self.media_control.is_none(){self.media_control=smtc::ControlWorker::start(ctx.clone());}
                    match self.media_control.as_ref().ok_or(()).and_then(|worker|worker.submit(command,source.clone())){
                        Ok(Some(rx))=>self.music_volume_rx=Some((source,rx)),
                        _=>self.app.say(daozai::tr!("音乐应用音量暂不可调，请稍后重试", "Music app volume is unavailable. Try again shortly.")),
                    }
                }
                #[cfg(windows)]
                Cmd::OpenPluginNotice{source,id,session}=>{
                    self.app.request_plugin_notice_open(&source,&id,&session);
                }
                Cmd::ViewMessenger(unread)=>{
                    #[cfg(windows)] {
                        let was_pending=self.app.pending_messengers.contains(&unread);
                        self.clear_exited_messengers(ctx);
                        if !self.app.pending_messengers.contains(&unread){
                            if was_pending{
                                messenger::windows::trace(format!("唤起 {} 账号 {}：未开始，账号进程已退出",unread.source.name(),unread.pid));
                                self.app.messenger_unavailable(OpenError::Exited.message(unread.source));
                            }
                            continue;
                        }
                        if self.tray_opening.is_some(){
                            messenger::windows::trace(format!("唤起 {} 账号 {}：未开始，上一次唤起还没结束",unread.source.name(),unread.pid));
                            self.app.messenger_unavailable(OpenError::Busy.message(unread.source));ctx.request_repaint();continue;
                        }
                        match self.messengers.request(unread,&self.app.settings).start(ctx.clone()){
                            Ok(rx)=>self.tray_opening=Some((unread,rx)),
                            Err(error)=>{
                                messenger::windows::trace(format!("唤起 {} 账号 {}：未开始 {error:?}",unread.source.name(),unread.pid));
                                if error==OpenError::Unidentified{self.app.reveal_messenger_notice(unread);}
                                self.app.messenger_unavailable(error.message(unread.source));ctx.request_repaint();
                            }
                        }
                    }
                }
                Cmd::RestartApp=>{
                    if !self.restart_app(){self.app.say(daozai::tr!("无法重新启动岛仔，请从托盘退出后手动打开", "Could not restart Daozai. Quit from the tray and reopen it."));}
                }
                Cmd::Open(p) => {if let Err(e)=open_path(&p){self.app.say(e);}},
                Cmd::OpenUrl(url)=>{
                    if let Some(url)=daozai::mail::web_url(&url) {
                        if open_path(std::path::Path::new(&url)).is_err(){self.app.say(daozai::tr!("无法打开默认浏览器，请检查 Windows 默认应用设置", "Could not open the browser. Check the Windows default apps."));}
                    }
                },
                Cmd::CalendarImport=>{
                    #[cfg(windows)] match daozai::system::pick_files_for(daozai::tr!("选择要导入的日历文件（.ics）", "Choose calendar files to import (.ics)"),true){
                        Ok(files)=>if !files.is_empty(){
                            let read:Vec<(String,String)>=files.iter().map(|path|{
                                let name=path.file_name().map(|n|n.to_string_lossy().to_string()).unwrap_or_default();
                                let text=std::fs::read(path).ok().filter(|raw|raw.len()<=20*1024*1024).map(|raw|String::from_utf8_lossy(&raw).into_owned()).unwrap_or_default();
                                (name,text)
                            }).collect();
                            let note=self.app.import_ics(&read);self.app.say(note);
                        },
                        Err(e)=>self.app.say(daozai::tr!("无法选择文件：{}", "Could not select files: {}";e.code())),
                    }
                },
                Cmd::AddFiles=>{
                    #[cfg(windows)] match daozai::system::pick_files(){Ok(files)=>if !files.is_empty(){self.app.on_drop(files);self.app.show_page(3);},Err(e)=>self.app.say(daozai::tr!("无法选择文件：{}", "Could not select files: {}";e.code()))}
                },
                Cmd::DragFile(p)=>{
                    #[cfg(windows)] if let Err(e)=daozai::system::drag_file(&p){self.app.say(daozai::tr!("无法拖出文件：{}", "Could not drag out the file: {}";e.code()));}
                    ctx.input_mut(|i| i.pointer=Default::default());
                },
                Cmd::DisconnectNotifications=>{#[cfg(windows)]{self.incoming=None;self.app.settings.read_notifications=false;self.app.settings.save();self.app.listener_status=daozai::tr!("已断开，不再读取 Windows 通知", "Disconnected from Windows notifications").into();}},
                Cmd::Reveal(p)=>{let _=daozai::child_process::spawn(std::process::Command::new("explorer.exe").arg(format!("/select,{}",p.display())));},
                Cmd::QuotaChooseFile=>{
                    #[cfg(windows)] match daozai::system::pick_files_for(daozai::tr!("选择 AI 账号的登录 JSON 文件", "Choose the AI account sign-in JSON file"),false){Ok(files)=>if let Some(path)=files.into_iter().next(){self.app.quota_set_source(path);},Err(_)=>self.app.say(daozai::tr!("无法选择登录文件", "Could not select the sign-in file"))}
                },
                Cmd::QuotaRefresh=>{
                    if self.quota_at.ready(Duration::from_secs(15)) {
                        let (active,config)=(self.app.quota_active(),self.app.quota_config());let accounts:Vec<_>=config.accounts.iter().filter(|a|active && a.enabled).cloned().collect();
                        if self.quota.refresh(accounts.clone()){self.app.quota_pending(&accounts);self.quota_at=PollClock::now();}
                    }else{self.app.say(daozai::tr!("请稍后再刷新", "Try refreshing again shortly"));}
                },
                Cmd::QuotaConnected=>{self.quota_sig=None;},
                Cmd::SetAutostart(on)=>{
                    #[cfg(windows)] self.set_autostart(on);
                    #[cfg(not(windows))] let _=on;
                },
                Cmd::SetVolume(v)=>{
                    #[cfg(windows)] daozai::system::set_volume(v);
                    self.volume_quiet=PollClock::now();
                },
                Cmd::ToggleMute=>{
                    #[cfg(windows)] daozai::system::toggle_mute();
                    self.volume_quiet=PollClock::now();
                },
                Cmd::Copy(text)=>{ctx.copy_text(text);self.app.say(daozai::tr!("已复制", "Copied"));},
                Cmd::Notify(title,body,sound)=>{
                    #[cfg(windows)] {
                        if sound==app::NotificationSound::Health {daozai::tray::play_health_sound();}
                        if let Some(tray)=&self.tray {
                            tray.notify(App::notification_title(&title),App::notification_body(&title,&body).as_ref(),sound==app::NotificationSound::System);
                        }
                    }
                },
                cmd @ (Cmd::RequestNotifications|Cmd::RequestQqNotifications)=>{
                    #[cfg(windows)] {self.app.settings.qq_only=matches!(cmd,Cmd::RequestQqNotifications);self.app.settings.read_notifications=true;self.app.settings.save();self.incoming=None;match daozai::system::connect_with_settings(ctx.clone(),&self.app.settings){Ok(rx)=>{self.incoming=Some(rx);self.app.listener_status=daozai::tr!("正在请求 Windows 通知权限…", "Requesting access to Windows notifications…").into();},Err(e)=>self.app.listener_status=daozai::tr!("Windows 未允许读取通知：{}。需要相应的系统权限或应用身份。", "Windows denied access to notifications: {}. Check permissions and app identity.";e.code())}}
                },
                // 模块关闭时设置项已置灰；万一仍有命令到达，只提示，不为它临时启动服务。
                Cmd::MailSync=>if let Some(mail)=&self.mail {
                    let enabled=self.app.mail_active();
                    let accounts=if enabled{self.app.mail_accounts().to_vec()}else{Vec::new()};
                    mail.sync(&accounts,self.app.settings.mail_interval);
                    self.mail_sig=Some((enabled,self.app.settings.mail_interval,self.app.mail_accounts().to_vec()));
                },
                Cmd::MailTest(account,password)=>match &self.mail {Some(mail)=>mail.test(account,password),None=>self.app.say(module_off())},
                Cmd::MailManage(request)=>match &self.mail {Some(mail)=>mail.manage(request),None=>self.app.say(module_off())},
                Cmd::CalendarTest(cfg,password)=>match &self.cal {Some(cal)=>cal.test(cfg,password),None=>self.app.say(module_off())},
                Cmd::CalendarSync=>match &self.cal {Some(cal)=>cal.sync_now(),None=>self.app.say(module_off())},
                Cmd::CalendarMonth(month)=>if let Some(cal)=&self.cal {cal.view_month(month);},
                Cmd::CalendarForget=>{
                    if let Err(error)=daozai::calendar::forget_config(){self.app.say(&error);continue;}
                    if let Some(old)=self.app.forget_calendar(){daozai::calendar::secrets::delete(&old);}
                    if let Some(cal)=&self.cal {
                        let configs=self.app.calendar_configs();
                        cal.configure(configs.clone(),self.app.settings.calendar_auto_sync);
                        self.cal_sig=Some((configs,self.app.settings.calendar_auto_sync));
                    }
                },
                Cmd::Focus => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
            }
        }


        #[cfg(windows)]
        let autostart = {
            if self.app.settings_open {
                if self.autostart.1.ready(Duration::from_secs(1)) {
                    self.autostart = (daozai::tray::autostart_status(), PollClock::now());
                }
                ctx.request_repaint_after(Duration::from_secs(1));
            } else {
                self.autostart.1 = PollClock::default();
            }
            self.autostart.0
        };
        #[cfg(not(windows))] let autostart = daozai::model::AutostartState::Off;
        let settings_start=Instant::now();
        self.app.settings_ui(ctx, autostart);
        #[cfg(windows)]
        daozai::native::set_mouse_passthrough_key(self.app.active_mouse_passthrough_key());
        let settings_cost=settings_start.elapsed();
        #[cfg(windows)]
        if Self::sync_capture_exclusion(&mut self.app, self.native.as_mut()) {
            ctx.request_repaint();
        }
        self.app.mail_reader_ui(ctx);
        // 交互切换以帧起点为准，扣掉本帧已经花费的时间。
        #[cfg(windows)] let repaint_after=if self.hidden {Duration::from_secs(1)}
            else if interactive_transition {visual_interval.saturating_sub(self.frame_at.elapsed())}
            else {out.repaint_after};
        #[cfg(not(windows))] let repaint_after=out.repaint_after;
        schedule_repaint(ctx,repaint_after);
        // 只记慢帧：卡顿反馈时能直接看出是渲染慢还是输入被吞（页面/展开状态一并记下）。
        let elapsed=frame_start.elapsed();
        if elapsed>=Duration::from_millis(60) {
            let (page,open)=self.app.debug_state();
            let timestamp=chrono::Utc::now().timestamp_millis();
            let pid=std::process::id();
            #[cfg(windows)]
            let window_details=window_timings.map(|(timings,repaint,hover)|{
                format!("｜窗口分段（ms） {timings}、重绘调度 {:.1}、悬停 {:.1}",
                    repaint.as_secs_f64()*1000.0,hover.as_secs_f64()*1000.0)
            }).unwrap_or_default();
            #[cfg(not(windows))]
            let window_details="";
            daozai::resources::append_log(&daozai::model::config_dir().join("diagnostics"),"frames",
                &format!("帧 {:.0} ms｜页面 {}｜展开 {}｜前置 {:.0}｜岛体 {:.0}（插件 {:.1}）｜窗口 {:.0}｜设置 {:.0}｜time_ms={timestamp} pid={pid} compat={}{window_details}",
                    elapsed.as_secs_f64()*1000.0,page,open,pre_cost.as_secs_f64()*1000.0,draw_cost.as_secs_f64()*1000.0,
                    daozai::resources::PLUGIN_FRAME_US.load(std::sync::atomic::Ordering::Relaxed) as f64/1000.0,
                    native_cost.as_secs_f64()*1000.0,settings_cost.as_secs_f64()*1000.0,self.app.render_compat_running));
        }
        // 设了 DAOZAI_FRAME_TRACE 时逐帧记下动画帧：上一帧逻辑和逻辑之外（绘制、读回、提交、等待）各占多少。
        thread_local!{
            static PREVIOUS_FRAME:std::cell::Cell<Option<(Instant,Duration,Instant)>>=const{std::cell::Cell::new(None)};
            static PREVIOUS_PARTS:std::cell::Cell<[Duration;4]>=const{std::cell::Cell::new([Duration::ZERO;4])};
        }
        let parts=PREVIOUS_PARTS.replace([pre_cost,settings_cost,elapsed.saturating_sub(pre_cost+draw_cost+native_cost+settings_cost),update_start.elapsed().saturating_sub(elapsed)]);
        // 动画帧会请求很快的下一帧；闲置和定时刷新不计。
        let animating=out.repaint_after<=Duration::from_millis(34)
            || ctx.requested_repaint_last_pass() && std::env::var_os("DAOZAI_FRAME_TRACE").is_some();
        if let Some((start,logic,previous_update))=PREVIOUS_FRAME.get().filter(|_|animating) {
            let interval=frame_start.duration_since(start);
            if std::env::var_os("DAOZAI_FRAME_TRACE").is_some() {
                let (page,open)=self.app.debug_state();
                daozai::resources::append_log(&daozai::model::config_dir().join("diagnostics"),"frames",
                    &format!("间隔 {:.0} ms｜页面 {}｜展开 {}｜上帧逻辑 {:.1}（前置 {:.1}、设置窗口 {:.1}、其余 {:.1}、材质与提醒 {:.1}）｜逻辑之外 {:.1}｜本帧岛体 {:.1}（插件 {:.1}）｜窗口 {:.1}｜本帧前置：{}｜过渡 {} 交互起点 {} 兼容 {}｜读回 {}×{}｜分层呈现 {} {:.2} ms｜屏幕目标 {:.2} ms｜更新间隔 {:.2} ms｜设置 {}",
                        interval.as_secs_f64()*1000.0,page,open,logic.as_secs_f64()*1000.0,
                        parts[0].as_secs_f64()*1000.0,parts[1].as_secs_f64()*1000.0,parts[2].as_secs_f64()*1000.0,parts[3].as_secs_f64()*1000.0,
                        interval.saturating_sub(logic).as_secs_f64()*1000.0,draw_cost.as_secs_f64()*1000.0,
                        daozai::resources::PLUGIN_FRAME_US.load(std::sync::atomic::Ordering::Relaxed) as f64/1000.0,
                        native_cost.as_secs_f64()*1000.0,pre_parts,out.interactive_transition,
                        _frame.interactive_frame_start.is_some(),self.app.render_compat_running,
                        readback_trace.0[0], readback_trace.0[1], readback_trace.2, readback_trace.1.as_secs_f64() * 1000.0,
                        self.interaction_interval.as_secs_f64()*1000.0,update_start.duration_since(previous_update).as_secs_f64()*1000.0,self.app.settings_open));
            }
        }
        PREVIOUS_FRAME.set(Some((frame_start,elapsed,update_start)));
    }
}

// ---------------- 额度线程对齐 ----------------

/// 额度线程只关心总开关和账号身份；别名、置顶只影响显示，改了不重新查询。
/// `enabled` 是生效的开关：AI 额度模块开启且额度设置里打开。
fn quota_sig(enabled:bool,config:&daozai::quota::Config)->(bool,Vec<daozai::quota::Account>){
    (enabled,config.accounts.iter().cloned().map(|mut a|{a.alias.clear();a.pinned=false;a}).collect())
}

/// 与 `quota_sig(enabled,config)==*known` 等价，但每帧调用时不复制账号。
fn quota_sig_matches(known:&(bool,Vec<daozai::quota::Account>),enabled:bool,config:&daozai::quota::Config)->bool{
    known.0==enabled && known.1.len()==config.accounts.len() && known.1.iter().zip(&config.accounts).all(|(known,current)|{
        // 不用 `..`：账号新增字段时这里会编译失败，提醒决定新字段是否需要重新查询。
        let daozai::quota::Account{id,provider,alias:_,source,slot,enabled,pinned:_}=current;
        known.id==*id && known.provider==*provider && known.source==*source && known.slot==*slot && known.enabled==*enabled
    })
}

#[cfg(windows)]
fn messenger_foreground_sources(pending:&[app::Unread],changed:bool,poll_due:bool)->Vec<app::Messenger>{
    let mut sources=Vec::new();
    if changed || poll_due{
        for unread in pending{
            // 任务栏窗口切到前台时可能仍在最小化，定期复查已知账号，覆盖同一窗口恢复的情况。
            if !changed && (unread.pid==0 || unread.source.adapter().capture!=messenger::Capture::Taskbar){continue;}
            if !sources.contains(&unread.source){sources.push(unread.source);}
        }
    }
    sources
}

#[cfg(all(test,windows))]
mod messenger_foreground_tests {
    use super::*;
    use app::{Messenger,Unread};

    #[test]
    fn restored_taskbar_clients_get_rechecked_without_another_foreground_event(){
        let pending=[
            Unread{source:Messenger::Feishu,pid:21,window:42},
            Unread::of(Messenger::DingTalk),
            Unread{source:Messenger::Wechat,pid:22,window:43},
            Unread{source:Messenger::Qq,pid:23,window:44},
        ];
        assert_eq!(messenger_foreground_sources(&pending,true,false),[Messenger::Feishu,Messenger::DingTalk,Messenger::Wechat,Messenger::Qq]);
        assert!(messenger_foreground_sources(&pending,false,false).is_empty());
        assert_eq!(messenger_foreground_sources(&pending,false,true),[Messenger::Feishu,Messenger::Wechat]);
    }
}

#[cfg(test)]
mod quota_sig_tests {
    use super::*;
    use daozai::quota::{Account,Config};

    fn account(id:&str)->Account{
        Account{id:id.into(),provider:daozai::quota::Provider::Claude,alias:"工作".into(),source:"a.json".into(),slot:None,enabled:true,pinned:false}
    }

    #[test]
    fn matching_without_copy_agrees_with_the_copied_signature(){
        let mut config=Config::default();
        config.accounts=vec![account("a"),account("b")];
        let known=quota_sig(true,&config);
        assert!(quota_sig_matches(&known,true,&config));
        let mut display_only=config.clone();display_only.accounts[0].alias="改名".into();display_only.accounts[1].pinned=true;
        assert!(quota_sig_matches(&known,true,&display_only),"改别名、置顶不应重新查询");
        assert_eq!(quota_sig(true,&display_only),known);
        let changes:[fn(&mut Config);6]=[
            |c|c.enabled=false,
            |c|c.accounts[1].enabled=false,
            |c|c.accounts[0].source="b.json".into(),
            |c|c.accounts[0].slot=Some("org".into()),
            |c|{c.accounts.pop();},
            |c|c.accounts.swap(0,1),
        ];
        for change in changes {
            let mut changed=config.clone();change(&mut changed);
            assert!(!quota_sig_matches(&known,changed.enabled,&changed));
            assert_ne!(quota_sig(changed.enabled,&changed),known,"两种判断必须一致");
        }
        assert!(!quota_sig_matches(&known,false,&config),"关闭 AI 额度模块后应停止查询");
    }
}

// ---------------- 系统信息 ----------------

#[cfg(any(windows,test))]
fn paced_frame_start(target:Instant,actual:Instant,interval:Duration,reset:bool)->Instant {
    // 一帧内的小幅迟醒沿用原时基，错过较多则从现在起算，避免连续补帧。
    if reset || actual.saturating_duration_since(target)>interval/4 {actual} else {target.min(actual)}
}

#[cfg(any(windows,test))]
fn transition_readback_wait(last:Option<Instant>,now:Instant,screen:Duration,visual:Duration,immediate:bool)->Option<Duration>{
    if immediate || visual<=screen {return None;}
    let wait=visual.saturating_sub(now.saturating_duration_since(last?));
    (!wait.is_zero()).then_some(wait)
}

fn schedule_repaint(ctx:&egui::Context,interval:Duration){
    // egui 会预减一帧；本程序自行调度刷新，补回后才能保持实际的等待间隔。
    let predicted=ctx.input(|i|Duration::from_secs_f32(i.predicted_dt));
    ctx.request_repaint_after(interval.saturating_add(predicted));
}

#[cfg(test)]
mod repaint_tests {
    use super::*;

    fn scheduled_delay(interval:Duration,predicted_dt:f32,immediate:bool)->Duration{
        let ctx=egui::Context::default();
        let mut delay=Duration::ZERO;
        for frame in 0..4 {
            let output=ctx.run(egui::RawInput{time:Some(frame as f64),predicted_dt,..Default::default()},|ctx|{
                if immediate{ctx.request_repaint();}
                schedule_repaint(ctx,interval);
            });
            delay=output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        delay
    }

    #[test]
    fn background_repaint_keeps_the_requested_frame_interval(){
        for fps in [240.0,144.0,120.0,60.0,30.0,20.0,10.0,1.0] {
            let interval=Duration::from_secs_f64(1.0/fps);
            for screen_hz in [60.0,120.0,144.0] {
                let actual=scheduled_delay(interval,1.0/screen_hz,false);
                assert!(actual.abs_diff(interval)<Duration::from_micros(1),"屏幕 {screen_hz} Hz，目标 {fps} 帧：{actual:?}");
            }
        }
    }

    #[test]
    fn interaction_and_service_events_still_repaint_immediately(){
        assert_eq!(scheduled_delay(Duration::from_secs(1),1.0/144.0,true),Duration::ZERO);
    }

    #[test]
    fn slight_wakeup_jitter_does_not_drift_over_many_frames(){
        let start=Instant::now();
        for hz in [60.0,144.0] {
            let period=Duration::from_secs_f64(1.0/hz);
            let mut frame=start;
            for tick in 1..=240 {
                let target=frame+period;
                frame=paced_frame_start(target,target+Duration::from_millis(1),period,false);
                assert_eq!(frame,start+period*tick,"{hz} Hz 的第 {tick} 帧丢失了时基");
            }
        }
    }

    #[test]
    fn long_idle_or_a_missed_frame_starts_a_new_period(){
        let target=Instant::now();
        let period=Duration::from_secs_f64(1.0/120.0);
        for late in [period/2,period*2,Duration::from_secs(2)] {
            let now=target+late;
            assert_eq!(paced_frame_start(target,now,period,false)+period,now+period);
        }
        let switched=target+Duration::from_millis(1);
        assert_eq!(paced_frame_start(target,switched,period,true),switched);
    }

    #[test]
    fn layered_canvas_keeps_its_rate_and_input_can_interrupt_the_wait(){
        let at=Instant::now();
        let screen=Duration::from_secs_f64(1.0/144.0);
        let visual=Duration::from_secs_f64(1.0/30.0);
        let elapsed=Duration::from_millis(10);
        assert_eq!(transition_readback_wait(Some(at),at+elapsed,screen,visual,false),Some(visual-elapsed));
        assert_eq!(transition_readback_wait(Some(at),at+elapsed,screen,visual,true),None);
        assert_eq!(transition_readback_wait(Some(at),at+visual,screen,visual,false),None);
        assert_eq!(transition_readback_wait(Some(at),at,screen,screen,false),None);
    }
}

#[cfg(windows)]
fn local_now() -> (String, String, String) {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st = unsafe { GetLocalTime() };
    let wd = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
    let weekday = (st.wDayOfWeek as usize).min(6);
    let date = if daozai::locale::is_english() {
        let days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        format!("{}, {} {}", days[weekday], months[st.wMonth.clamp(1,12) as usize-1], st.wDay)
    } else {
        format!("{}月{}日 {}", st.wMonth, st.wDay, wd[weekday])
    };
    (
        format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond),
        format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay),
        date,
    )
}

#[cfg(not(windows))]
fn local_now() -> (String, String, String) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    (format!("{h:02}:{m:02}:{s:02}"), "1970-01-01".into(), daozai::tr!("1月1日 周四", "Thu, Jan 1").into())
}

#[cfg(windows)]
fn read_power() -> (Option<u8>, bool) {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut st = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut st) }.is_ok() {
        let pct = if st.BatteryLifePercent == 255 { None } else { Some(st.BatteryLifePercent) };
        (pct, st.ACLineStatus == 1)
    } else {
        (None, false)
    }
}

#[cfg(not(windows))]
fn read_power() -> (Option<u8>, bool) {
    (None, true)
}

#[cfg(windows)]
fn desktop_cursor() -> Option<(i32,i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some((p.x,p.y))
}

#[cfg(not(windows))]
fn desktop_cursor() -> Option<(i32,i32)> {
    None
}

#[cfg(windows)]
fn open_path(p: &std::path::Path)->Result<(),String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{ShellExecuteExW,SHOpenWithDialog,SHELLEXECUTEINFOW,OPENASINFO,SEE_MASK_FLAG_NO_UI,OAIF_EXEC};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let mut wide: Vec<u16> = p.as_os_str().encode_wide().collect();
    wide.push(0);
    let mut info=SHELLEXECUTEINFOW{cbSize:std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,fMask:SEE_MASK_FLAG_NO_UI,lpVerb:windows::core::w!("open"),lpFile:PCWSTR(wide.as_ptr()),nShow:SW_SHOWNORMAL.0,..Default::default()};
    open_path_result(p,unsafe{ShellExecuteExW(&mut info)},||unsafe{
        SHOpenWithDialog(None,&OPENASINFO{pcszFile:PCWSTR(wide.as_ptr()),oaifInFlags:OAIF_EXEC,..Default::default()})
    })
}

#[cfg(windows)]
fn open_path_result(p:&std::path::Path,result:windows::core::Result<()>,choose:impl FnOnce()->windows::core::Result<()>)->Result<(),String>{
    use windows::Win32::Foundation::{ERROR_CANCELLED,ERROR_NO_ASSOCIATION};
    let result=match result{
        Err(error) if error.code()==windows::core::HRESULT::from_win32(ERROR_NO_ASSOCIATION.0)&&p.is_file()=>choose(),
        other=>other,
    };
    match result{
        Err(error) if error.code()==windows::core::HRESULT::from_win32(ERROR_CANCELLED.0)=>Ok(()),
        other=>other.map_err(|_|daozai::tr!("无法打开，请检查文件位置和默认应用", "Could not open. Check the file location and default apps.").into()),
    }
}

#[cfg(not(windows))]
fn open_path(_p: &std::path::Path)->Result<(),String> {Ok(())}

#[cfg(all(test,windows))]
mod open_path_tests {
    use super::*;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED,ERROR_CANCELLED,ERROR_FILE_NOT_FOUND,ERROR_NO_ASSOCIATION};
    fn error(code:windows::Win32::Foundation::WIN32_ERROR)->windows::core::Error{windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(code.0))}

    #[test]
    fn unassociated_files_offer_open_with_and_cancellation_is_normal(){
        let path=std::env::temp_dir().join(format!("岛仔 无关联-{}.daozai-open-test",std::process::id()));
        std::fs::write(&path,b"fixture").unwrap();
        for cancel in [false,true]{
            let mut chosen=false;
            let result=open_path_result(&path,Err(error(ERROR_NO_ASSOCIATION)),||{chosen=true;if cancel{Err(error(ERROR_CANCELLED))}else{Ok(())}});
            std::fs::remove_file(&path).unwrap();
            assert!(chosen,"文件没有默认关联时应提供系统打开方式");
            assert_eq!(result,Ok(()),"用户取消选择不应显示打开失败");
            if !cancel{std::fs::write(&path,b"fixture").unwrap();}
        }
    }

    #[test]
    fn default_apps_urls_and_other_errors_never_open_the_file_picker(){
        let file=std::env::temp_dir().join(format!("daozai-open-errors-{}",std::process::id()));
        std::fs::write(&file,b"fixture").unwrap();
        for result in [Ok(()),Err(error(ERROR_ACCESS_DENIED)),Err(error(ERROR_FILE_NOT_FOUND))]{
            let success=result.is_ok();
            let actual=open_path_result(&file,result,||panic!("已有默认程序或其他打开错误不应弹出选择器"));
            assert_eq!(actual.is_ok(),success);
        }
        assert!(open_path_result(&file,Err(error(ERROR_NO_ASSOCIATION)),||Err(error(ERROR_ACCESS_DENIED))).is_err(),"选择器失败应保留错误提示");
        std::fs::remove_file(file).unwrap();
        for (path,result,success) in [
            ("https://example.com",Ok(()),true),
            ("https://example.com",Err(error(ERROR_NO_ASSOCIATION)),false),
            ("missing.daozai-open-test",Err(error(ERROR_NO_ASSOCIATION)),false),
            ("missing.daozai-open-test",Err(error(ERROR_FILE_NOT_FOUND)),false),
            ("blocked.daozai-open-test",Err(error(ERROR_ACCESS_DENIED)),false),
        ]{
            let actual=open_path_result(std::path::Path::new(path),result,||panic!("非文件关联问题不能弹出打开方式"));
            assert_eq!(actual.is_ok(),success);
        }
    }
}

fn main() -> std::process::ExitCode {
    #[cfg(all(windows, feature = "sdk-js"))]
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--codex-task-hook") {
        daozai::sdk_spike::codex_tasks::run_hook();
        return std::process::ExitCode::SUCCESS;
    }
    #[cfg(any(feature="sdk-js",feature="sdk-wasm"))]
    if let Some(code)=daozai::sdk_spike::command(){return code;}
    daozai::locale::set(daozai::model::Settings::load().language);
    diagnostics::install();
    // 收集诊断：在单实例检查、创建窗口和初始化显卡之前处理，岛仔启动即崩溃、卡死时也能用。
    #[cfg(windows)]
    if daozai::diagnostics_tool::requested(std::env::args()) {
        return match daozai::diagnostics_tool::run(&daozai::model::config_dir()) {
            Ok(_) => std::process::ExitCode::SUCCESS,
            Err(error) => {diagnostics::report(daozai::tr!("诊断收集未完成。", "Could not finish collecting diagnostics."), &error); std::process::ExitCode::FAILURE}
        };
    }
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            diagnostics::report(daozai::tr!("岛仔启动或运行失败。", "Daozai could not start or encountered an error."), &error.to_string());
            std::process::ExitCode::FAILURE
        }
    }
}

// 性能复测使用独立数据目录，避开日常岛仔的托盘和安装信息。
/// 本进程在 DX12 适配器上的显存（本地段）与共享内存（非本地段）占用，由系统按进程统计，含驱动内部分配。
#[cfg(windows)]
fn dxgi_memory_usage(adapter:&eframe::wgpu::Adapter)->Option<[usize;2]> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::{IDXGIAdapter3,DXGI_MEMORY_SEGMENT_GROUP_LOCAL,DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL};
    let raw=unsafe{adapter.as_hal::<eframe::wgpu::hal::api::Dx12,_,_>(|hal|hal.map(|adapter|adapter.raw_dxgi_adapter().clone()))}?;
    let adapter:IDXGIAdapter3=raw.cast().ok()?;
    let query=|group|{
        let mut info=windows::Win32::Graphics::Dxgi::DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        unsafe{adapter.QueryVideoMemoryInfo(0,group,&mut info)}.ok().map(|()|info.CurrentUsage as usize)
    };
    Some([query(DXGI_MEMORY_SEGMENT_GROUP_LOCAL)?,query(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)?])
}

/// 兼容渲染（DX12）运行中的检查，见 `graphics::select_display_adapter`。
#[cfg(windows)]
#[derive(Default)]
struct RendererWatch {
    checked:PollClock,
    startup_monitor:Option<isize>,
    mismatch:Option<(isize,u8)>,
    done:bool,
}

#[cfg(windows)]
impl RendererWatch {
    fn new()->Self {
        Self { startup_monitor: graphics::island_monitor(), ..Self::default() }
    }

    fn monitor_mismatch(&mut self,island:isize,owns_display:bool,other_adapter:bool)->bool {
        if owns_display {
            self.startup_monitor=None;
        }
        // 启动时已尝试过该屏幕对应的显卡。如果仍在原屏，保留能工作的渲染器。
        if owns_display || !other_adapter || self.startup_monitor==Some(island) {
            self.mismatch=None;
            return false;
        }
        let count=self.mismatch.filter(|(monitor,_)|*monitor==island)
            .map_or(1,|(_,count)|count.saturating_add(1));
        self.mismatch=Some((island,count));
        count>=2
    }

    /// 返回需要重启的原因。每个进程最多触发一次。
    fn check(&mut self,state:&eframe::egui_wgpu::RenderState,guarded:bool)->Option<String> {
        if self.done || !daozai::renderer::compat_dx12() {return None;}
        // 资源保护已熔断且内存严重超标：DX12 在这台电脑上内存失控（#351），下次启动改用 Vulkan。
        if guarded {
            let private=daozai::resources::snapshot().map_or(0,|value|value.private_bytes);
            if private>=1536*1024*1024 && daozai::renderer::request_backend_fallback(&format!("{:.1}GB",private as f64/(1u64<<30) as f64)) {
                self.done=true;
                return Some(format!("Direct3D 12 内存失控（{} MB），改用 Vulkan",private>>20));
            }
        }
        if !self.checked.ready(Duration::from_secs(5)) {return None;}
        self.checked=PollClock::now();
        let Some(island)=graphics::island_monitor() else {
            self.mismatch=None;
            return None;
        };
        let owns_display=graphics::adapter_monitors(&state.adapter).contains(&island);
        let other_adapter=!owns_display
            && state.available_adapters.iter().any(|adapter|graphics::adapter_monitors(adapter).contains(&island));
        // 连续两次（约 10 秒）都不一致才重启，避免拖动或插拔屏幕的过程中反复切换。
        if !self.monitor_mismatch(island,owns_display,other_adapter)
            || !diagnostics::display_adapter_restart_allowed() {return None;}
        self.done=true;
        Some(format!("岛所在的屏幕改由另一块显卡驱动（当前 {}），重启以换用该显卡",state.adapter.get_info().name))
    }
}

#[cfg(all(windows,test))]
#[test]
fn renderer_watch_retries_only_for_a_stable_display_change() {
    let mut watch=RendererWatch { startup_monitor:Some(1), ..Default::default() };
    for _ in 0..2 {
        assert!(!watch.monitor_mismatch(1,false,true));
    }
    assert!(!watch.monitor_mismatch(2,false,true));
    assert!(!watch.monitor_mismatch(3,false,true));
    assert!(watch.monitor_mismatch(3,false,true));
    assert!(!watch.monitor_mismatch(1,true,false));
    assert!(!watch.monitor_mismatch(1,false,true));
    assert!(watch.monitor_mismatch(1,false,true));
}

fn profiling_island()->bool {
    cfg!(feature="sdk-js") && std::env::var_os("DAOZAI_DATA_DIR").is_some() && std::env::args().any(|a|a=="--sdk-profile-island")
}

#[cfg(all(windows, feature = "sdk-material"))]
fn replace_material_window(fallback: bool) -> bool {
    let args: &[&str] = match (fallback, profiling_island()) {
        (true, true) => &[daozai::material::FALLBACK_ARG, "--sdk-profile-island"],
        (true, false) => &[daozai::material::FALLBACK_ARG],
        (false, true) => &["--sdk-profile-island"],
        (false, false) => &[],
    };
    diagnostics::spawn_replacement_with_args(args)
}

#[cfg(all(windows, feature = "sdk-material"))]
fn request_material_restart(app: &mut App, ctx: &egui::Context, fallback: bool) -> bool {
    if replace_material_window(fallback) {
        app.save_window_before_exit();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        true
    } else {
        app.say(daozai::tr!("无法重新启动岛仔，请从托盘退出后手动打开", "Could not restart Daozai. Quit from the tray and reopen it."));
        ctx.request_repaint();
        false
    }
}

#[cfg(all(windows, feature = "sdk-js", feature = "sdk-material"))]
fn persist_material_failure(app: &mut App) {
    if let Err(error) = app.deactivate_material() {
        daozai::material::Runtime::report_failure(&format!("无法保存材质停用状态：{error}"));
    }
}

#[cfg(all(windows, feature = "sdk-material"))]
fn disable_material(app: &mut App, ctx: &egui::Context, error: String, _installed: bool) {
    daozai::material::Runtime::report_failure(&error);
    #[cfg(feature = "sdk-js")]
    if _installed {
        persist_material_failure(app);
    }
    if !request_material_restart(app, ctx, true) {
        app.alert("材质加载失败", error, 0, false);
    }
}

fn run() -> eframe::Result<()> {
    // 自动重启或「立即重启」拉起的新进程：先等旧进程退出，再做单实例检查。
    diagnostics::wait_for_previous_instance();
    // 单实例（与原版同名互斥体）
    #[cfg(windows)]
    if !profiling_island() && !daozai::tray::single_instance() {
        if !daozai::tray::activate_existing(std::env::args().any(|arg|arg=="--calendar")) {
            diagnostics::report("岛仔已在运行，但暂时无法打开窗口。\n请稍后重试；若仍无法打开，请在任务管理器的“详细信息”中结束 daozai.exe 后重试。", "已有实例可能正在启动或已无响应。请稍后重试；若仍无法打开，请在任务管理器的“详细信息”中结束 daozai.exe，再重新启动。");
        }
        return Ok(());
    }
    #[cfg(windows)]
    if !profiling_island(){std::thread::spawn(daozai::record_install_size);}
    diagnostics::startup("初始化图形窗口");
    let viewport = egui::ViewportBuilder::default()
        .with_title("岛仔").with_icon(daozai::theme::app_icon())
        .with_inner_size([app::CANVAS_W, app::WIN_H])
        .with_decorations(false)
        .with_transparent(true)
        .with_active(false)
        .with_resizable(false)
        .with_taskbar(false)
        .with_always_on_top()
        .with_visible(false);
    let opts = eframe::NativeOptions { viewport, vsync: !cfg!(windows), ..Default::default() };
    graphics::run(opts,|opts|{
        let result=eframe::run_native("岛仔",opts,Box::new(|cc|Ok(Box::new(Shell::new(cc)))));
        #[cfg(all(windows, feature = "sdk-material"))]
        if daozai::material::report_run_failure(&result) {
            #[cfg(feature = "sdk-js")]
            if !daozai::material::debug_requested() {
                use daozai::sdk_spike::LocalPlugins;
                let mut plugins = LocalPlugins::open(daozai::model::config_dir().join("local-plugins"));
                if let Err(error) = plugins.activate_material(None, false) {
                    daozai::material::Runtime::report_failure(&format!("无法保存材质停用状态：{error}"));
                }
            }
            if replace_material_window(true) { return Ok(()); }
        }
        result
    })
}
