//! 同心额度环、账号选择及账号设置。
use crate::{app::{App,Cmd},extras::{settings_control_row},paint::{Card,H},quota::{self,Accent,Account,Amount,Config,Provider,RelayIcon,Snapshot},theme::{self,W}};
#[cfg(all(windows, feature = "sdk-material"))]
use crate::material::ControlRole;
use eframe::egui::{self,Color32};
use std::collections::{HashMap,HashSet};
use chrono::Datelike;

fn claude_local_notice()->&'static str {
    crate::tr!("由于 Claude 对网络使用环境要求较高，岛仔不会使用登录凭证向 Claude 服务发送任何请求，只读取本机用量记录与缓存，自动显示其中的重置时间；缺少有效记录时，显示“重置时间未知”。", "Daozai reads local Claude usage records and cached reset times. It does not send requests to Claude using your credentials. Missing reset times are shown as unknown.")
}

#[derive(Default)]
pub(crate) struct State {
    cache_path:Option<std::path::PathBuf>,
    pub config:Config,pub rows:HashMap<String,Result<Snapshot,String>>,pub busy:HashSet<String>,
    /// 每日耗费账本，和快照缓存放在同一目录。
    pub usage:quota::history::History,
    #[cfg(feature = "sdk-js")]
    selected_plugin: Option<(String, String)>,
    pub provider:Provider,pub alias:String,pub source:String,pub note:String,
    pub relay_manual:bool,
    pub relay_user_token:bool,pub relay_user_id:String,
    pub relay_script:String,pub relay_access_token:String,
    pub connect_open:bool,pub connect_target:Option<String>,
    pub login:Option<quota::grok::Login>,
    pub workbuddy_connecting:Option<quota::workbuddy::Connect>,
    pub deepseek_connecting:Option<quota::deepseek::Connect>,pub deepseek_key:String,
    pub api_connecting:Option<quota::api::Connect>,pub api_key:String,
    pub detail_account:Option<String>,
    pub kiro_connecting:Option<quota::kiro::Connect>,
    pub stale:HashMap<String,String>,
    pub gemini_connecting:Option<quota::gemini::Connect>,pub gemini_email:String,pub gemini_cookie:String,
    pub doubao_connecting:Option<quota::doubao::Connect>,pub doubao_cookie:String,
}
impl State {
    fn balance_text(&self,id:&str)->Option<String>{let s=self.rows.get(id)?.as_ref().ok()?;s.wallet.as_ref().map(|w|w.primary().compact()).or_else(||s.credits.as_ref().map(|c|c.compact())).or_else(||s.relay.as_ref().map(|q|q.compact()))}
    fn balance_loading(&self,id:&str)->bool{self.balance_text(id).is_none()&&(self.busy.contains(id)||!self.rows.contains_key(id))}
    /// 环类账号跟随在图标右侧的数字：有具体点数时取主周期剩余点数（如 Kiro 的 904）。
    fn ring_tail_text(&self,id:&str)->Option<String>{self.rows.get(id)?.as_ref().ok()?.rings().first()?.amount.as_ref().map(Amount::short)}
    /// 常驻胶囊里紧跟图标的文字：余额类给余额，点数类给剩余点数。
    fn tail_text(&self,id:&str)->Option<String>{self.balance_text(id).or_else(||self.ring_tail_text(id))}
    pub fn load()->Self {
        if cfg!(test){return Self::default();}
        let mut state=Self::restore(Config::load(),crate::model::config_dir().join("ai-quota-cache.json"));
        if let Err(error)=quota::api::cleanup_pending(&state.config){state.note=error;}state
    }

    fn restore(config:Config,path:std::path::PathBuf)->Self {
        let mut state=Self{config,usage:quota::history::History::load(&history_file(&path)),cache_path:Some(path.clone()),..Default::default()};
        let cache:serde_json::Value=std::fs::read(path).ok()
            .and_then(|raw|serde_json::from_slice(&raw).ok()).unwrap_or_default();
        for a in &state.config.accounts {
            if a.provider==Provider::ZCode{
                state.rows.insert(a.id.clone(),Err(quota::ZCODE_RECONNECT.into()));
                continue;
            }
            let Some(snapshot)=a.cached_snapshot(&cache)else{continue;};
            state.rows.insert(a.id.clone(),Ok(snapshot));
            state.stale.insert(a.id.clone(),crate::tr!("上次记录，等待刷新", "Last record · waiting to refresh").into());
        }
        // Claude 桌面版自带用量历史，先回填，其他账号从本次安装开始累积。
        let now=chrono::Local::now();
        if state.config.accounts.iter().any(|a|a.provider==Provider::Claude&&state.usage.backfill_claude(a,now)){state.save_usage();}
        state
    }

    fn usage_path(&self)->Option<std::path::PathBuf>{self.cache_path.as_deref().map(history_file)}
    fn save_usage(&self){
        if let Some(path)=self.usage_path(){self.usage.save(&path);}
    }
    /// 每次额度刷新成功后记一笔账；只有内容变化才落盘。
    fn record_usage(&mut self,id:&str){
        let Some(account)=self.config.accounts.iter().find(|a|a.id==id).cloned()else{return;};
        let Some(Ok(snapshot))=self.rows.get(id).cloned()else{return;};
        if self.usage.record(&account,&snapshot,chrono::Local::now()){self.save_usage();}
    }

    fn save_snapshots(&self){
        let Some(path)=&self.cache_path else{return;};
        let mut entries=serde_json::Map::new();
        for a in &self.config.accounts {
            // CLI 的额度报告不含账号 ID，跨启动无法确认读数属于当前登录。
            if a.provider==Provider::Antigravity{continue;}
            if let Some(Ok(snapshot))=self.rows.get(&a.id) {
                let mut entry=serde_json::json!({"provider":a.provider.name(),"slot":a.slot,"source":a.source,"snapshot":snapshot});
                if a.provider==Provider::Claude{entry["local_identity_checked"]=a.cache_identity_marker();}
                entries.insert(a.id.clone(),entry);
            }
        }
        if let Ok(raw)=serde_json::to_vec(&entries){let _=crate::model::atomic_write(path,&raw);}
    }

    fn connect_kiro(&mut self,target:Option<&Account>,connected:quota::kiro::Connected)->Result<(),String>{
        let mut next=self.config.clone();let id=quota::kiro::apply_connection(&mut next,target,&connected)?;
        next.save_checked()?;self.config=next;
        self.stale.remove(&id);self.busy.remove(&id);self.rows.insert(id,Ok(connected.snapshot));self.save_snapshots();self.connect_target=None;Ok(())
    }
    pub fn receive(&mut self,mut event:quota::Event){
        self.busy.remove(&event.id);
        if !self.config.accounts.iter().any(|a|a.id==event.id && a.enabled){return;}
        if let Some(account)=self.config.accounts.iter().find(|a|a.id==event.id&&a.provider==Provider::Kiro).cloned(){
            if let Ok(snapshot)=&event.result{
                let verified=(||{
                    quota::kiro::check_owner(&account,snapshot)?;
                    if account.slot.is_none(){
                        let owner=snapshot.kiro.as_ref().unwrap().owner.clone();
                        if self.config.accounts.iter().any(|a|a.id!=account.id&&a.provider==Provider::Kiro&&a.slot.as_deref()==Some(&owner)){return Err(crate::tr!("此 Kiro 账号已经连接，请移除重复的登录文件", "This Kiro account is already connected. Remove the duplicate login file.").into());}
                        let mut next=self.config.clone();next.accounts.iter_mut().find(|a|a.id==account.id).unwrap().slot=Some(owner);
                        next.save_checked()?;self.config=next;
                    }
                    Ok::<_,String>(())
                })();
                if let Err(error)=verified{event.result=Err(error);}
            }
        }
        if let Err(error)=&event.result{
            let is_antigravity=self.config.accounts.iter().any(|a|a.id==event.id&&a.provider==Provider::Antigravity);
            if !is_antigravity&&matches!(self.rows.get(&event.id),Some(Ok(_))){
                self.stale.insert(event.id,error.clone());return;
            }
        }
        let success=event.result.is_ok();let recorded=event.id.clone();
        let old_local_record=self.config.accounts.iter().any(|a|a.id==event.id&&a.provider==Provider::Claude)&&event.result.as_ref().is_ok_and(|s|chrono::Utc::now().timestamp()-s.at>1800);
        self.stale.remove(&event.id);
        if old_local_record{self.stale.insert(event.id.clone(),crate::tr!("本地记录较旧，等待 Claude 更新", "Local record is old. Waiting for Claude to update.").into());}
        self.rows.insert(event.id,event.result);
        if success{self.save_snapshots();self.record_usage(&recorded);}
    }
}
fn history_file(cache:&std::path::Path)->std::path::PathBuf{cache.with_file_name("ai-quota-history.json")}
fn accent_color(accent:Accent,provider:Provider)->Color32{
    if accent==Accent::Brand&&provider==Provider::DeepSeek{return Color32::from_rgb(77,107,254);}
    let accent=if accent==Accent::Brand{match provider{Provider::Codex|Provider::OpenCodeGo|Provider::Kiro=>Accent::Violet,Provider::Claude=>Accent::Orange,Provider::Kimi=>Accent::Blue,Provider::GrokBot=>Accent::Green,Provider::Gemini=>Accent::Cyan,Provider::ZCode|Provider::Glm|Provider::Doubao=>Accent::Blue,Provider::WorkBuddy=>Accent::Green,Provider::DeepSeek=>Accent::Blue,Provider::MiniMax=>Accent::Pink,_=>Accent::Cyan}}else{accent};
    let (r,g,b)=match accent{Accent::Brand|Accent::Violet=>(142,67,255),Accent::Orange=>(255,116,26),Accent::Blue=>(40,126,255),Accent::Cyan=>(0,213,242),Accent::Pink=>(255,43,132),Accent::Gold=>(255,190,0),Accent::Green=>(52,221,145)};
    Color32::from_rgb(r,g,b)
}
fn accent_colors(config:&Config,a:&Account)->[Color32;2]{
    let main=accent_color(config.colors.get(&a.id).copied().unwrap_or_default(),a.provider);
    [main,crate::paint::mix(main,Color32::WHITE,0.16)]
}
fn color_picker(ui:&mut egui::Ui,provider:Provider,value:&mut Accent){
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(),30.0),egui::Layout::left_to_right(egui::Align::Center),|ui|{
        ui.label(egui::RichText::new(crate::tr!("颜色", "Color")).size(12.0).color(theme::GRAY));
        if ui.selectable_label(*value==Accent::Brand,egui::RichText::new(crate::tr!("默认", "Default")).size(12.0)).on_hover_text(crate::tr!("跟随厂商", "Service color")).clicked(){*value=Accent::Brand;}
        for accent in Accent::ALL.into_iter().skip(1){
            let (rect,response)=ui.allocate_exact_size(egui::vec2(22.0,25.0),egui::Sense::click());
            let on=*value==accent;
            if response.on_hover_text(accent.label()).clicked(){*value=accent;}
            if on{ui.painter().circle_stroke(rect.center(),10.0,egui::Stroke::new(1.5,Color32::WHITE));}
            ui.painter().circle_filled(rect.center(),7.0,accent_color(accent,provider));
        }
        ui.label(egui::RichText::new(value.label()).size(12.0).color(theme::GRAY));
    });
}
pub(crate) fn bar_tooltip(response:egui::Response,text:String)->egui::Response{
    let ctx=&response.ctx;let id=response.id.with("bar-tooltip");
    if response.hovered()&&!ctx.input(|i|i.pointer.any_down()){
        let now=ctx.input(|i|i.time);
        let since=ctx.data_mut(|data|*data.get_temp_mut_or_insert_with(id,||now));
        if now-since>=0.5{
            egui::Area::new(id).order(egui::Order::Tooltip).fixed_pos(response.rect.left_bottom()+egui::vec2(0.0,4.0)).interactable(false).show(ctx,|ui|{
                egui::Frame::popup(ui.style()).show(ui,|ui|{ui.label(&text);});
            });
        }else{ctx.request_repaint_after_secs((0.5-(now-since))as f32);}
    }else{ctx.data_mut(|data|data.remove::<f64>(id));}
    response
}
/// 这些厂商的图标自带品牌配色（官方方形标），直接使用原图；其余统一压成白色标识。
fn keeps_brand_color(provider:Provider)->bool{matches!(provider,Provider::WorkBuddy|Provider::ZCode|Provider::MiniMax|Provider::Kiro|Provider::Doubao)}
fn logo_texture(ctx:&egui::Context,provider:Provider,pixels:u32)->Option<egui::TextureHandle>{
    let key=egui::Id::new(("quota-logo",provider.name(),pixels));
    if let Some(texture)=ctx.data_mut(|data|data.get_temp::<egui::TextureHandle>(key)){return Some(texture);}
    // WorkBuddy 图标来自官方 WorkBuddyAI 客户端的 workbuddy-app-icon SVG，保留原始配色。
    let mut image=if provider==Provider::Doubao{
        let bitmap=image::load_from_memory(include_bytes!("../assets/ai-icons/doubao.png")).ok()?.resize_exact(pixels,pixels,image::imageops::FilterType::Lanczos3).to_rgba8();
        egui::ColorImage::from_rgba_unmultiplied([pixels as usize,pixels as usize],bitmap.as_raw())
    }else{
        let bytes:&[u8]=match provider{Provider::ZCode=>include_bytes!("../assets/ai-icons/zcode.svg"),Provider::Codex=>include_bytes!("../assets/ai-icons/codex.svg"),Provider::Claude=>include_bytes!("../assets/ai-icons/claude.svg"),Provider::Kimi=>include_bytes!("../assets/ai-icons/kimi.svg"),Provider::GrokBot=>include_bytes!("../assets/ai-icons/grokbot.svg"),Provider::Gemini=>include_bytes!("../assets/ai-icons/gemini.svg"),Provider::Antigravity=>include_bytes!("../assets/ai-icons/antigravity.svg"),Provider::WorkBuddy=>include_bytes!("../assets/ai-icons/workbuddy.svg"),Provider::DeepSeek=>include_bytes!("../assets/ai-icons/deepseek.svg"),Provider::Kiro=>include_bytes!("../assets/ai-icons/kiro.svg"),Provider::OpenCodeGo=>include_bytes!("../assets/ai-icons/opencode.svg"),Provider::MiniMax=>include_bytes!("../assets/ai-icons/minimax.svg"),Provider::Glm=>include_bytes!("../assets/ai-icons/glm.svg"),_=>include_bytes!("../assets/ai-icons/api-key.svg")};
        egui_extras::image::load_svg_bytes_with_size(bytes,Some(egui::load::SizeHint::Size(pixels,pixels))).ok()?
    };
    // 白色标识使用矢量覆盖率，避免透明边缘再次变暗。
    for pixel in &mut image.pixels{if keeps_brand_color(provider){continue;}*pixel=if provider==Provider::DeepSeek{Color32::from_rgba_unmultiplied(77,107,254,pixel.a())}else{Color32::from_white_alpha(pixel.a())};}
    let texture=ctx.load_texture(format!("quota-logo-{}-{pixels}",provider.name()),image,egui::TextureOptions::LINEAR);
    if (!provider.balance()||provider.relay())&&!keeps_brand_color(provider){crate::skin_paint::mark_monochrome(texture.id());}else{crate::skin_paint::mark_colored(texture.id());}
    ctx.data_mut(|data|data.insert_temp(key,texture.clone()));Some(texture)
}
fn relay_logo_texture(ctx:&egui::Context,provider:Provider,icon:RelayIcon,pixels:u32)->Option<egui::TextureHandle>{
    let bytes:&[u8]=match icon{
        RelayIcon::Key=>return logo_texture(ctx,provider,pixels),
        RelayIcon::Layers=>include_bytes!("../assets/ai-icons/relay-layers.svg"),
        RelayIcon::Plane=>include_bytes!("../assets/ai-icons/relay-plane.svg"),
        RelayIcon::Bolt=>include_bytes!("../assets/ai-icons/relay-bolt.svg"),
        RelayIcon::Link=>include_bytes!("../assets/ai-icons/relay-link.svg"),
        RelayIcon::Arrows=>include_bytes!("../assets/ai-icons/relay-arrows.svg"),
        RelayIcon::Box=>include_bytes!("../assets/ai-icons/relay-box.svg"),
        RelayIcon::Blossom=>include_bytes!("../assets/ai-icons/relay-blossom.svg"),
    };
    let key=egui::Id::new(("relay-logo",icon.key(),pixels));
    if let Some(texture)=ctx.data(|data|data.get_temp(key)){return Some(texture);}
    let image=egui_extras::image::load_svg_bytes_with_size(bytes,Some(egui::load::SizeHint::Size(pixels,pixels))).ok()?;
    let texture=ctx.load_texture(format!("relay-logo-{}-{pixels}",icon.key()),image,egui::TextureOptions::LINEAR);
    crate::skin_paint::mark_colored(texture.id());
    ctx.data_mut(|data|data.insert_temp(key,texture.clone()));
    Some(texture)
}

fn logo(c:&Card,provider:Provider,x:f32,y:f32,size:f32){
    account_logo(c,provider,RelayIcon::Key,x,y,size);
}

fn account_logo(c:&Card,provider:Provider,icon:RelayIcon,x:f32,y:f32,size:f32){
    let ctx=c.ui.ctx();let ppp=ctx.pixels_per_point();let center=c.pos(x,y);
    let pixels=(size*c.s*ppp).round().max(1.0) as u32;let half=pixels as f32/2.0;
    let min=egui::pos2((center.x*ppp-half).round()/ppp,(center.y*ppp-half).round()/ppp);
    let rect=egui::Rect::from_min_size(min,egui::Vec2::splat(pixels as f32/ppp));
    if let Some(texture)=relay_logo_texture(ctx,provider,icon,pixels){c.painter.image(texture.id(),rect,egui::Rect::from_min_max(egui::pos2(0.0,0.0),egui::pos2(1.0,1.0)),Color32::WHITE);}
}

fn relay_icon_image(ui:&egui::Ui,provider:Provider,icon:RelayIcon)->Option<egui::Image<'static>>{
    let size=18.0;
    let pixels=(size*ui.ctx().pixels_per_point()).round().max(1.0) as u32;
    let texture=relay_logo_texture(ui.ctx(),provider,icon,pixels)?;
    let tint=if icon==RelayIcon::Key{ui.visuals().text_color()}else{Color32::WHITE};
    Some(egui::Image::from_texture((texture.id(),egui::Vec2::splat(size))).tint(tint))
}

fn relay_icon_picker(ui:&mut egui::Ui,provider:Provider,icon:&mut RelayIcon){
    ui.horizontal(|ui|{
        let label=ui.label(egui::RichText::new(crate::tr!("图标", "Icon")).size(12.0));
        if let Some(image)=relay_icon_image(ui,provider,*icon){ui.add(image);}
        let _=egui::ComboBox::from_id_salt("relay-icon").width(124.0)
            .selected_text(icon.label())
            .show_ui(ui,|ui|{
                for choice in RelayIcon::ALL{
                    let button=match relay_icon_image(ui,provider,choice){
                        Some(image)=>egui::Button::image_and_text(image,choice.label()),
                        None=>egui::Button::new(choice.label()),
                    };
                    if ui.add_sized([ui.available_width(),25.0],button.selected(choice==*icon)).clicked(){
                        *icon=choice;
                        ui.close_menu();
                    }
                }
            }).response.labelled_by(label.id);
    });
}
fn deepseek_badge_svg(skin:crate::model::Skin)->String{
    use crate::model::Skin;
    let (fill,rim)=match skin{Skin::Classic=>("#e9edff","#cfd7ff"),Skin::Cream=>("#e9edff","#dce2fc"),Skin::GlassLight=>("#f5f7ff","#dfe5fa"),Skin::GlassDark|Skin::Fluid=>("#dce4fa","#b8c9ec")};
    let whale=include_str!("../assets/ai-icons/deepseek.svg").replace("currentColor","#4d6bfe").replace("width=\"1em\"","x=\"12.5\" width=\"75\"").replace("height=\"1em\"","y=\"12.5\" height=\"75\"");
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><circle cx=\"50\" cy=\"50\" r=\"48\" fill=\"{fill}\" stroke=\"{rim}\" stroke-width=\"3\"/>{whale}</svg>")
}
fn deepseek_badge(c:&Card,skin:crate::model::Skin,x:f32,y:f32,size:f32){
    let ctx=c.ui.ctx();let ppp=ctx.pixels_per_point();let pixels=(size*c.s*ppp).round().max(1.0) as u32;
    let key=egui::Id::new(("deepseek-badge",skin.key(),pixels));
    let texture=ctx.data_mut(|data|data.get_temp::<egui::TextureHandle>(key)).or_else(||{
        let image=egui_extras::image::load_svg_bytes_with_size(deepseek_badge_svg(skin).as_bytes(),Some(egui::load::SizeHint::Size(pixels,pixels))).ok()?;
        let texture=ctx.load_texture(format!("deepseek-badge-{}-{pixels}",skin.key()),image,egui::TextureOptions::LINEAR);
        crate::skin_paint::mark_colored(texture.id());
        ctx.data_mut(|data|data.insert_temp(key,texture.clone()));Some(texture)
    });
    if let Some(texture)=texture{
        let center=c.pos(x,y);let half=pixels as f32/2.0;let min=egui::pos2((center.x*ppp-half).round()/ppp,(center.y*ppp-half).round()/ppp);
        c.painter.image(texture.id(),egui::Rect::from_min_size(min,egui::Vec2::splat(pixels as f32/ppp)),egui::Rect::from_min_max(egui::Pos2::ZERO,egui::pos2(1.0,1.0)),Color32::WHITE);
    }
}
fn quota_rings(c:&Card,x:f32,y:f32,size:f32,colors:[Color32;2],remaining:impl ExactSizeIterator<Item=f32>){
    let dual=remaining.len()>1;
    let stroke=if dual{if size<35.0{2.2}else{6.5}}else{(size*0.102).clamp(3.0,6.5)};
    let radius=size/2.0-stroke/2.0-1.0;
    let gap=if size<35.0{1.5}else{3.0};
    let start=-std::f32::consts::FRAC_PI_2;
    for (i,value) in remaining.take(2).enumerate(){
        let r=radius-i as f32*(stroke+gap);
        let col=colors[i];let dark=crate::paint::mix(col,Color32::BLACK,0.8);
        if value>=100.0||value<=0.0{
            let color=if value>=100.0{col}else{dark};
            if dual{c.ring_centered(x,y,r,stroke,color);}else{c.ring(x,y,r,stroke,color);}
        }else{
            let end=start+std::f32::consts::TAU*value/100.0;
            c.arc(x,y,r,end,start+std::f32::consts::TAU,stroke,dark);
            c.arc(x,y,r,start,end,stroke,col);
            for angle in [start,end]{c.circle(x+r*angle.cos(),y+r*angle.sin(),stroke/2.0,col);}
        }
    }
}
fn quota_ring_number(c:&Card,x:f32,y:f32,value:&str){
    let large=if value.len()>2{22.0}else{28.0};
    let number_width=c.text_w(value,large,W::Bold);let width=number_width+c.text_w("%",11.0,W::Semibold)+2.0;
    let left=x-width/2.0;c.centered_text(left,y,value,large,W::Bold,theme::WHITE,H::Left);
    c.centered_text(left+number_width+2.0,y+3.0,"%",11.0,W::Semibold,theme::GRAY,H::Left);
}
fn ring(c:&Card,a:&Account,snapshot:Option<&Snapshot>,x:f32,y:f32,size:f32,colors:[Color32;2]){
    let windows=snapshot.map(Snapshot::rings).unwrap_or_default();let dual=windows.len()>1;
    quota_rings(c,x,y,size,colors,windows.iter().map(|w|w.remaining));
    if a.provider==Provider::Kiro{logo(c,a.provider,x,y,if size<35.0{if dual{10.0}else{12.0}}else if dual{24.0}else{34.0});}
    else if matches!(a.provider,Provider::ZCode|Provider::Antigravity)&&windows.is_empty(){logo(c,a.provider,x,y,if size<35.0{size-3.0}else{size*0.72});}
    else if size<35.0 {logo(c,a.provider,x,y,if dual{10.0}else{12.0});}else if dual {logo(c,a.provider,x,y,24.0);}else if let Some(w)=windows.first(){
        let value=if a.provider==Provider::Antigravity{w.value_text().trim_end_matches('%').to_owned()}else{format!("{:.0}",w.remaining)};
        quota_ring_number(c,x,y,&value);
    }else{c.centered_text(x,y,"—",24.0,W::Semibold,theme::DIM,H::Center);}
}
fn reset_text(at:Option<i64>,now:&chrono::DateTime<chrono::Local>)->String {
    let Some(at)=at.and_then(|at|chrono::DateTime::from_timestamp(at,0)) else{return crate::tr!("重置时间未知", "Reset time unknown").into();};
    let at=at.with_timezone(&chrono::Local);
    if at.timestamp()<=now.timestamp(){return crate::tr!("等待刷新", "Waiting to refresh").into();}
    let format=if at.date_naive()==now.date_naive(){crate::tr!("今天 %H:%M 重置", "Resets today at %H:%M")}else if at.year()==now.year(){crate::tr!("%-m月%-d日 %H:%M 重置", "Resets %b %-d at %H:%M")}else{crate::tr!("%Y/%-m/%-d %H:%M 重置", "Resets %Y/%-m/%-d at %H:%M")};
    at.format(format).to_string()
}
#[cfg(feature = "sdk-js")]
fn plugin_quota_colors()->[Color32;2]{
    [theme::CYAN,crate::paint::mix(theme::CYAN,Color32::WHITE,0.16)]
}
#[cfg(feature = "sdk-js")]
fn draw_plugin_quota(c:&Card,name:&str,quota:&crate::quota_plugin::PluginQuota){
    let colors=plugin_quota_colors();
    let remaining:Vec<_>=quota.windows.iter().filter_map(|window|window.percent()).take(2).collect();
    quota_rings(c,103.0,105.0,70.0,colors,remaining.iter().copied());
    if let [percent]=remaining.as_slice(){
        let value=if *percent>0.0&&*percent<1.0{"<1".into()}else{format!("{percent:.0}")};
        quota_ring_number(c,103.0,105.0,&value);
    }else{
        let label=if quota.windows.iter().all(|w|w.used.is_some()){crate::tr!("用量", "Usage")}else{crate::tr!("额度", "Quota")};
        c.centered_text(103.0,105.0,label,12.0,W::Semibold,theme::GRAY,H::Center);
    }
    c.text(157.0,64.0,&c.fit(&crate::tr!("{name} · 插件", "{name} · Plugin";),12.0,W::Semibold,197.0),12.0,W::Semibold,theme::WHITE,H::Left);
    let now=chrono::Local::now();
    for (i,window) in quota.windows.iter().enumerate(){
        let y=83.0+i as f32*23.0;
        let value=window.value_text();
        let value_width=112.0;
        let preferred_size=15.0;
        let value_size=(preferred_size*(value_width-2.0)/c.text_w(&value,preferred_size,W::Semibold).max(value_width-2.0)).max(11.0);
        let shown=c.fit(&value,value_size,W::Semibold,value_width);
        let label_width=190.0-c.text_w(&shown,value_size,W::Semibold);
        let color=if window.remaining==Some(0.0)||window.percent()==Some(0.0){Color32::from_rgb(255,166,77)}else{theme::WHITE};
        c.text(157.0,y,&c.fit(&window.label,11.0,W::Semibold,label_width.max(0.0)),11.0,W::Semibold,theme::WHITE,H::Left);
        c.text(355.0,y,&shown,value_size,W::Semibold,color,H::Right);
        if window.reset_at.is_some(){
            c.text(157.0,y+12.0,&c.fit(&reset_text(window.reset_at,&now),9.0,W::Regular,197.0),9.0,W::Regular,theme::GRAY,H::Left);
        }
        if shown!=value{
            c.hit(235.0,y-13.0,122.0,16.0,("plugin-quota-value",i)).on_hover_text(value);
        }
    }
    if let Some(at)=quota.expires_at.and_then(|at|chrono::DateTime::from_timestamp(at,0)){
        let text=crate::tr!("{} 到期", "Expires {}";at.with_timezone(&chrono::Local).format("%Y/%-m/%-d %H:%M"));
        c.text(157.0,154.0,&c.fit(&text,9.0,W::Regular,197.0),9.0,W::Regular,theme::GRAY,H::Left);
    }
}
fn snapshot_details(snapshot:&Snapshot)->String{
    if let Some(relay)=&snapshot.relay{return relay.full();}
    if snapshot.kiro.is_some(){return kiro_details(snapshot);}
    let mut lines=Vec::new();let now=chrono::Local::now();
    for w in snapshot.windows.iter().chain(snapshot.extra.iter()){
        let value=if snapshot.antigravity.is_some(){w.value_text()}else{format!("{:.1}%",w.remaining)};
        lines.push(crate::tr!("{}：剩余 {} · {}", "{}: {} left · {}";w.display_label(),value,reset_text(w.reset,&now)));
    }
    if let Some(details)=&snapshot.antigravity{
        if let Some(mode)=details.mode{lines.push(mode.label().into());}
        for window in &details.unavailable{
            let mut line=crate::tr!("{}：{}", "{}: {}";quota::display_label(&window.label),if window.disabled{crate::tr!("已停用", "Disabled")}else{crate::tr!("不可用", "Unavailable")});
            if window.reset.is_some(){line.push_str(&format!(" · {}",reset_text(window.reset,&now)));}
            lines.push(line);
        }
        if let Some(credits)=details.credits{
            let time=details.credits_at.and_then(|at|chrono::DateTime::from_timestamp(at,0))
                .map(|at|crate::tr!(" · {} 查询", " · checked {}";at.with_timezone(&chrono::Local).format("%H:%M"))).unwrap_or_default();
            lines.push(crate::tr!("AI 积分：{credits}{time}", "AI credits: {credits}{time}";));
        }
        if lines.is_empty(){lines.push(crate::tr!("额度暂不可用", "Quota unavailable").into());}
    }
    lines.join("\n")
}
fn antigravity_status(snapshot:&Snapshot)->&'static str{
    snapshot.antigravity.as_ref().and_then(|details|details.mode).map(|mode|mode.label())
        .unwrap_or(crate::tr!("额度暂不可用", "Quota unavailable"))
}
fn connection_group(provider:Provider)->Provider{
    if provider==Provider::ZCode{Provider::Glm}else if provider.relay(){Provider::NewApi}else{provider}
}
fn connection_name(provider:Provider)->&'static str{
    match connection_group(provider){Provider::Glm=>"GLM / ZCode",Provider::NewApi=>crate::tr!("中转站", "API relay"),other=>other.display_name()}
}
fn kiro_details(snapshot:&Snapshot)->String{
    let Some(details)=&snapshot.kiro else{return String::new();};
    let mut lines=details.pools.iter().map(|p|{
        let time=if let Some(at)=p.expires{
            chrono::DateTime::from_timestamp(at,0).map(|t|crate::tr!("{} 到期", "Expires {}";t.with_timezone(&chrono::Local).format("%Y/%-m/%-d %H:%M"))).unwrap_or_default()
        }else if p.reset.is_some(){reset_text(p.reset,&chrono::Local::now())}else{String::new()};
        crate::tr!("{}：{} 点{}", "{}: {} credits{}";quota::display_label(&p.label),p.amount.full(),if time.is_empty(){String::new()}else{format!(" · {time}")})
    }).collect::<Vec<_>>();
    for window in snapshot.windows.iter().skip(1){lines.push(crate::tr!("{}：{} 点 · {}", "{}: {} credits · {}";window.display_label(),window.value_text(),reset_text(window.reset,&chrono::Local::now())));}
    lines.join("\n")
}
fn quota_reset_text(snapshot:&Snapshot,window:&quota::Window,now:&chrono::DateTime<chrono::Local>)->String{
    if window.label=="可用点数"{
        if let Some(details)=&snapshot.kiro{return details.pools.first().map(|p|crate::tr!("月度 · {}", "Monthly · {}";reset_text(p.reset,now))).unwrap_or_default();}
    }
    reset_text(window.reset,now)
}
fn claude_disclaimer(ui:&mut egui::Ui){
    ui.separator();
    ui.label(egui::RichText::new(crate::tr!("免责声明", "Disclaimer")).size(12.0).strong());
    ui.add(egui::Label::new(egui::RichText::new(crate::tr!("岛仔为非官方辅助工具，数据仅供参考，以 Claude 官方显示为准；本地读取不构成账号安全保证。", "Daozai is an independent tool. The official Claude usage display is authoritative. Reading local records does not guarantee account security.")).size(12.0).color(crate::settings_theme::color(ui.ctx(),Color32::from_gray(180),Color32::from_gray(75)))).wrap());
}
impl App {
    fn quota_badge_skin(&self)->crate::model::Skin {
        use crate::model::Skin;
        if !self.glassy() { return self.effective_skin(); }
        if self.island_palette().is_some_and(|palette|palette.glass_chrome) {Skin::GlassLight}else{Skin::GlassDark}
    }
    pub(crate) fn quota_close_connection(&mut self){
        if let Some(connect)=&mut self.quota.kiro_connecting{connect.cancel();}
        self.quota.connect_open=false;self.quota.connect_target=None;
        self.quota.api_connecting=None;self.quota.api_key.clear();
        self.quota.relay_user_token=false;self.quota.relay_user_id.clear();
        self.quota.relay_script.clear();self.quota.relay_access_token.clear();
        self.quota.gemini_connecting=None;
        self.quota.deepseek_key.clear();self.quota.gemini_cookie.clear();
        self.quota.doubao_connecting=None;self.quota.doubao_cookie.clear();
    }
    pub(crate) fn quota_tick(&mut self){
        if (!self.settings_open||!self.quota.connect_open)&&self.quota.gemini_connecting.is_some(){self.quota.gemini_connecting=None;self.quota.gemini_cookie.clear();}
        if (!self.settings_open||!self.quota.connect_open)&&self.quota.doubao_connecting.is_some(){self.quota_close_connection();}
        if !self.settings_open && self.quota.api_connecting.is_some(){self.quota_close_connection();}
        if let Some(result)=self.quota.api_connecting.as_ref().and_then(|c|c.poll()){
            self.quota.api_connecting=None;
            // Only an open, current dialog may persist a validated key.
            if self.settings_open && self.quota.connect_open {
                match result.and_then(|v|v.finish()){
                    Ok(connected)=>{
                        let previous=self.quota.config.clone();
                        let outcome=self.quota.config.connect_api(&connected,self.quota.connect_target.as_deref()).and_then(|id|self.quota.config.save_checked().map(|_|id));
                        match outcome{
                            Ok(id)=>{
                                self.quota.rows.insert(id.clone(),Ok(connected.snapshot));self.quota.stale.remove(&id);self.quota.busy.remove(&id);self.quota.save_snapshots();self.quota.connect_target=None;self.quota.note=crate::tr!("已连接；数据以服务端返回为准", "Connected. Values come from the server.").into();self.pending.push(Cmd::QuotaConnected);
                            },
                            Err(error)=>{self.quota.config=previous;self.quota.note=error;}
                        }
                    },Err(error)=>self.quota.note=error
                }
                if let Err(error)=quota::api::cleanup_pending(&self.quota.config){self.quota.note=format!("{}；{error}",self.quota.note);}
            }
        }

        if !self.settings_open||!self.quota.connect_open{if let Some(connect)=&mut self.quota.kiro_connecting{connect.cancel();}}
        if let Some(result)=self.quota.kiro_connecting.as_ref().and_then(|c|c.poll()){
            let connect=self.quota.kiro_connecting.take().unwrap();
            if !connect.cancelled(){
                self.quota.note=match result.and_then(|connected|self.quota.connect_kiro(connect.target.as_ref(),connected)){Ok(())=>{self.pending.push(Cmd::QuotaConnected);crate::tr!("Kiro 已连接，用户身份已核验", "Kiro connected and account verified").into()},Err(error)=>error};
            }
        }
        if let Some(result)=self.quota.workbuddy_connecting.as_ref().and_then(|c|c.poll()){
            self.quota.workbuddy_connecting=None;
            match result{Ok(connected)=>{
                let id=self.quota.config.connect_workbuddy(connected.slot,connected.label);self.quota.stale.remove(&id);self.quota.rows.insert(id,Ok(connected.snapshot));self.quota.save_snapshots();self.quota.connect_target=None;self.quota.config.save();self.quota.note=crate::tr!("WorkBuddy 已连接", "WorkBuddy connected").into();self.pending.push(Cmd::QuotaConnected);
            },Err(error)=>self.quota.note=error}
        }

        if let Some(result)=self.quota.deepseek_connecting.as_ref().and_then(|connect|connect.poll()){
            self.quota.deepseek_connecting=None;
            match result{Ok(connected)=>{let old=self.quota.connect_target.as_ref().and_then(|id|self.quota.config.accounts.iter().find(|a|&a.id==id)).cloned();
                let id=if let Some(target)=self.quota.connect_target.as_deref(){match self.quota.config.reconnect_deepseek(target,connected.slot.clone(),connected.label){Ok(id)=>id,Err(error)=>{self.quota.note=error;return;}}}else{self.quota.config.connect_deepseek(connected.slot.clone(),connected.label)};
                if let Some(old)=old.filter(|a|a.slot.as_deref()!=Some(&connected.slot)){quota::deepseek::forget(&old);}
                self.quota.connect_target=None;self.quota.stale.remove(&id);self.quota.rows.insert(id,Ok(connected.snapshot));self.quota.save_snapshots();self.quota.config.save();self.quota.note=crate::tr!("DeepSeek 已连接", "DeepSeek connected").into();self.pending.push(Cmd::QuotaConnected);},Err(error)=>self.quota.note=error}
        }
        let result=self.quota.gemini_connecting.as_ref().and_then(|connect|connect.poll());
        if let Some(result)=result{
            self.quota.gemini_connecting=None;
            if self.settings_open&&self.quota.connect_open{
                match result.and_then(|v|v.finish()){Ok(connected)=>{
                    let previous=self.quota.config.clone();let id=self.quota.config.connect_gemini(connected.slot,connected.label);
                    if let Err(error)=self.quota.config.save_checked(){self.quota.config=previous;self.quota.note=error;}
                    else{self.quota.rows.insert(id.clone(),Ok(connected.snapshot));self.quota.stale.remove(&id);self.quota.save_snapshots();self.quota.connect_target=None;self.quota.gemini_cookie.clear();self.quota.note=crate::tr!("Gemini 已连接", "Gemini connected").into();self.pending.push(Cmd::QuotaConnected);}
                },Err(error)=>self.quota.note=error}
            }
        }
        if let Some(result)=self.quota.doubao_connecting.as_ref().and_then(|connect|connect.poll()){
            self.quota.doubao_connecting=None;
            if self.settings_open&&self.quota.connect_open{
                let target=self.quota.connect_target.clone();
                match result.and_then(|validated|validated.finish(&mut self.quota.config,target.as_deref())){
                    Ok(connected)=>{
                        self.quota.stale.remove(&connected.id);self.quota.busy.remove(&connected.id);self.quota.rows.insert(connected.id,Ok(connected.snapshot));
                        self.quota.save_snapshots();self.quota.connect_target=None;self.quota.doubao_cookie.clear();
                        self.quota.note=connected.cleanup_error.map(|error|crate::tr!("豆包已连接；{error}", "Doubao connected · {error}";)).unwrap_or_else(||crate::tr!("豆包已连接", "Doubao connected").into());self.pending.push(Cmd::QuotaConnected);
                    },Err(error)=>self.quota.note=error
                }
            }
        }
        let result=self.quota.login.as_ref().and_then(|login|login.poll());
        if let Some(result)=result{
            self.quota.login=None;
            match result{Ok(connected)=>{self.quota.config.connect_grok(connected.slot,connected.label);self.quota.config.save();self.quota.note=crate::tr!("Grok Bot 已连接", "Grok Bot connected").into();self.pending.push(Cmd::QuotaConnected);},Err(error)=>self.quota.note=error}
        }
    }
    fn quota_login(&mut self,alias:String){
        if self.quota.login.is_some(){return;}
        match quota::grok::Login::start(alias){Ok((login,url))=>{self.quota.login=Some(login);self.quota.note=crate::tr!("请在浏览器中完成登录，账号会自动添加", "Finish signing in through your browser to add the account.").into();self.pending.push(Cmd::OpenUrl(url));},Err(error)=>self.quota.note=error}
    }
    fn quota_start_kiro(&mut self,path:std::path::PathBuf){
        if self.quota.kiro_connecting.is_some(){return;}
        let target=self.quota.connect_target.as_ref().and_then(|id|self.quota.config.accounts.iter().find(|a|&a.id==id)).cloned();
        if self.quota.connect_target.is_some()&&target.is_none(){self.quota.note=crate::tr!("原账号已移除，请重新添加", "The original account was removed. Add it again.").into();return;}
        self.quota.note.clear();self.quota.kiro_connecting=Some(quota::kiro::Connect::start(path,self.quota.alias.clone(),target));
    }
    fn quota_ring_summary(&self,a:&Account,snapshot:Option<&Snapshot>)->String{
        if let Some(s)=snapshot{
            let summary=s.rings().iter().map(|w|w.summary()).collect::<Vec<_>>().join(" · ");
            if a.provider!=Provider::Antigravity||!summary.is_empty(){return summary;}
            return antigravity_status(s).into();
        }
        if self.quota.busy.contains(&a.id){return crate::tr!("正在更新", "Updating").into();}
        if a.provider==Provider::Antigravity{
            if let Some(Err(error))=self.quota.rows.get(&a.id){return error.clone();}
        }
        crate::tr!("额度暂不可用", "Quota unavailable").into()
    }
    pub fn quota_config(&self)->&Config{&self.quota.config}
    pub fn quota_pending(&mut self,accounts:&[Account]){self.quota.busy.extend(accounts.iter().filter(|a|a.can_refresh()).map(|a|a.id.clone()));}
    pub fn quota_event(&mut self,event:quota::Event){self.quota.receive(event);}
    pub fn quota_set_source(&mut self,path:std::path::PathBuf){self.quota.source=path.to_string_lossy().into_owned();}
    pub(crate) fn quota_bar_indices(&self)->Vec<usize>{
        if !self.quota.config.enabled || !self.quota.config.compact || !self.settings.visible_pages[6] || self.settings.minimal || self.notification_bell().is_some(){return vec![];}
        self.quota.config.pinned_indices()
    }
    /// 常驻胶囊第二页：当天耗费。没有采样、或当天还没消耗时返回 None，槽位停在额度页。
    fn quota_today_pill(&self,id:&str)->Option<String>{
        let summary=self.quota.usage.summary(id,chrono::Local::now().date_naive())?;
        // 只给数字：负号表示当天消耗，不加「今日」之类的前缀。
        (summary.today>0.0).then(||format!("−{}",summary.pill(summary.today)))
    }
    /// 悬停提示里的今日与近 7 天用量。
    fn quota_today_line(&self,id:&str)->Option<String>{
        let summary=self.quota.usage.summary(id,chrono::Local::now().date_naive())?;
        Some(crate::tr!("今日 {} · 近 7 天 {}", "Today {} · Last 7 days {}";summary.text(summary.today),summary.text(summary.week)))
    }
    /// 常驻胶囊里每个额度槽的实际宽度：按额度页与今日页里较宽的一页预留，轮播时不跳动。
    pub(crate) fn quota_balance_layout(&self,ctx:&egui::Context)->Vec<(usize,f32)>{
        self.quota_bar_indices().iter().enumerate().filter_map(|(position,index)|{
            let account=&self.quota.config.accounts[*index];
            let mut widest=0.0f32;let mut any=false;
            for text in [self.quota.tail_text(&account.id),self.quota_today_pill(&account.id)].into_iter().flatten(){
                let width=ctx.fonts(|fonts|fonts.layout_no_wrap(text,theme::font(theme::size::PILL_CLOCK,W::Bold),theme::WHITE).size().x).ceil();
                widest=widest.max(width);any=true;
            }
            if !any{
                return (account.provider.balance()&&self.quota.balance_loading(&account.id)).then_some((position,22.0));
            }
            Some((position,widest+6.0))
        }).collect()
    }
    pub(crate) fn draw_quota_bar(&mut self,c:&Card,cx:f32,layout:&crate::bar_layout::Layout){
        let indices=self.quota_bar_indices();let mut chosen=None;
        let roll=roll_state(self.t);
        let rotating=indices.iter().any(|index|self.quota_today_pill(&self.quota.config.accounts[*index].id).is_some());
        for (position,i)in indices.iter().enumerate(){
            let alpha=layout.pet_clearance(crate::bar_layout::quota_slot(position));
            let faded=c.faded(alpha);let faded=if alpha<0.8{faded.ghost()}else{faded};let c=&faded;
            let a=&self.quota.config.accounts[*i];let x=cx+layout.x[crate::bar_layout::quota_slot(position)].unwrap();
            let snapshot=self.quota.rows.get(&a.id).and_then(|r|r.as_ref().ok());
            if a.provider.balance(){
                let wide=true;let extra=if wide{layout.widths[crate::bar_layout::quota_slot(position)]-27.0}else{0.0};let icon_x=x-extra/2.0;
                if a.provider!=Provider::DeepSeek{account_logo(c,a.provider,self.quota.config.relay_icon(a),icon_x,15.0,22.0);}else{deepseek_badge(c,self.quota_badge_skin(),icon_x,15.0,24.0);}
                let loading=self.quota.balance_loading(&a.id);let stale=self.quota.stale.contains_key(&a.id);
                if stale||(!loading&&snapshot.is_none()){
                    c.circle(icon_x+9.0,24.0,3.8,Color32::BLACK);
                    c.circle(icon_x+9.0,24.0,2.5,Color32::from_rgb(240,165,84));
                }
                if wide{
                    if let Some(text)=self.quota.balance_text(&a.id){
                        let wallet=snapshot.and_then(|s|s.wallet.as_ref());
                        let color=if stale{theme::GRAY}else if wallet.is_some_and(|w|!w.available||w.primary().total<=0.0){Color32::from_rgb(255,166,77)}else{theme::WHITE};
                        let pages=(Some(text),self.quota_today_pill(&a.id));
                        roll_text(c,icon_x+18.0,21.0,&pages,roll,theme::size::PILL_CLOCK,W::Bold,color);
                    }else if loading{
                        let active=(self.t*3.0) as usize%3;
                        for dot in 0..3{c.circle(icon_x+20.0+dot as f32*5.0,15.0,1.65,theme::GRAY.gamma_multiply(if dot==active{1.0}else{0.35}));}
                        c.ui.ctx().request_repaint_after(std::time::Duration::from_millis(160));
                    }
                }
                let tip=match(self.quota.balance_text(&a.id),self.quota_today_line(&a.id)){(Some(balance),Some(today))=>format!("{} · {}\n{balance}\n{today}",a.provider.display_name(),a.alias),(Some(balance),None)=>format!("{} · {}\n{balance}",a.provider.display_name(),a.alias),_=>a.provider.display_name().to_owned()};
                if bar_tooltip(c.hit(x-(27.0+extra)/2.0,1.0,27.0+extra,28.0,("quota-pin",&a.id)),tip).clicked(){chosen=Some(a.id.clone());}continue;
            }
            // 有具体点数的额度（如 Kiro）在环右侧跟一段剩余点数，与余额类的排布一致。
            let extra=(layout.widths[crate::bar_layout::quota_slot(position)]-27.0).max(0.0);
            let x=if extra>0.0{x-extra/2.0}else{x};
            ring(c,a,snapshot,x,15.0,27.0,accent_colors(&self.quota.config,a));
            if extra>0.0{
                let stale=self.quota.stale.contains_key(&a.id);
                let pages=(self.quota.tail_text(&a.id),self.quota_today_pill(&a.id));
                roll_text(c,x+15.5,21.0,&pages,roll,theme::size::PILL_CLOCK,W::Bold,if stale{theme::GRAY}else{theme::WHITE});
            }
            let mut same=self.quota.config.accounts.iter().filter(|other|other.provider==a.provider && other.enabled);
            if same.clone().count()>1{let n=same.position(|other|other.id==a.id).unwrap_or(0)+1;c.circle(x+10.0,24.0,4.5,Color32::from_gray(225));c.text(x+10.0,26.8,&n.to_string(),6.5,W::Bold,Color32::BLACK,H::Center);}
            let summary=self.quota_ring_summary(a,snapshot);
            let detail=match self.quota_today_line(&a.id){Some(today)=>format!("{summary}\n{today}"),None=>summary};
            if bar_tooltip(c.hit(x-14.0,1.0,28.0+extra,28.0,("quota-pin",&a.id)),format!("{} · {}\n{}",a.provider.display_name(),a.alias,detail)).clicked(){chosen=Some(a.id.clone());}
        }
        if let Some(id)=chosen{
            #[cfg(feature = "sdk-js")]
            {self.quota.selected_plugin=None;}
            self.quota.config.selected=id;self.quota.config.save();self.show_page(6);
        }
        // 只在需要换页或正在滑动时排队重绘，停住的一页不额外唤醒。
        if rotating{let wait=roll_wait(self.t);c.ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(wait));}
    }
    pub(crate) fn page_quota(&mut self,c:&Card,header:&Card){
        if header.hit(303.0,8.0,32.0,21.0,"quota-refresh").on_hover_text(crate::tr!("刷新额度", "Refresh quota")).clicked(){
            #[cfg(feature = "sdk-js")]
            self.plugins.refresh_quota();
            self.pending.push(Cmd::QuotaRefresh);
        }
        header.text(319.0,23.0,if self.quota.busy.is_empty(){crate::tr!("刷新", "Refresh")}else{crate::tr!("更新中", "Updating")},10.5,W::Regular,theme::GRAY,H::Center);
        #[derive(Clone,Copy)]
        enum Source {
            Account(usize),
            #[cfg(feature = "sdk-js")]
            Plugin(usize),
        }
        let sources:Vec<_>=self.quota.config.ordered_indices(false).into_iter().map(Source::Account).collect();
        #[cfg(feature = "sdk-js")]
        let plugin_sources:Vec<_>=self.plugins.quota_sources().collect();
        let selected_account=self.quota.config.selected_index();
        let builtin_position=selected_account.and_then(|selected|sources.iter().position(|source|matches!(source,Source::Account(index) if *index==selected)));
        #[cfg(feature = "sdk-js")]
        let (sources,position)={
            let selected=self.quota.selected_plugin.as_ref()
                .filter(|(_, account)| account == &self.quota.config.selected)
                .and_then(|(selected, _)| plugin_sources.iter().position(|(id,_,_)|*id==selected));
            if selected.is_none(){
                self.quota.selected_plugin=None;
            }
            let mut sources=sources;
            let plugin_start=sources.len();
            sources.extend((0..plugin_sources.len()).map(Source::Plugin));
            let position=selected.map(|index|plugin_start+index).or(builtin_position);
            (sources,position)
        };
        #[cfg(not(feature = "sdk-js"))]
        let position=builtin_position;
        let Some(pos)=position.or_else(||(!sources.is_empty()).then_some(0)) else{
            c.text(43.0,61.0,crate::tr!("还没有添加 AI 账号", "No AI accounts added"),13.0,W::Bold,theme::WHITE,H::Left);
            c.text(43.0,80.0,crate::tr!("连接 AI 账号，查看剩余额度", "Connect an AI account to see its remaining quota"),10.5,W::Regular,theme::GRAY,H::Left);
            let(r,b)=crate::paint::material_capsule(c,43.0,92.0,94.0,24.0,"add-quota-account",theme::BTN,theme::BTN_HOVER,
                self.glassy().then_some((self.glass_controls_ready(),0.16,0.42)),
                #[cfg(all(windows, feature = "sdk-material"))] ControlRole::QuotaAdd);
            b.text(90.0,108.0,crate::tr!("添加账号", "Add account"),10.0,W::Semibold,theme::WHITE,H::Center);if r.clicked(){self.settings_tab=11;self.open_settings();}return;
        };
        let start=pos/3*3;
        let mut picked=None;
        if sources.len()>3{for (x,offset,label)in [(42.0,-1isize,"‹"),(357.0,1,"›")]{if c.hit(x-7.0,30.0,18.0,19.0,("quota-account-next",offset)).clicked(){picked=Some((pos as isize+offset).rem_euclid(sources.len() as isize) as usize);}c.text(x+2.0,44.0,label,13.0,W::Regular,theme::GRAY,H::Center);}}
        for (column,source) in sources.iter().skip(start).take(3).enumerate(){
            let (name,hit,tip,colors)=match *source{
                Source::Account(index)=>{
                    let a=&self.quota.config.accounts[index];
                    (a.alias.as_str(),format!("quota-account-{}",a.id),format!("{} · {}",a.provider.display_name(),a.alias),accent_colors(&self.quota.config,a))
                },
                #[cfg(feature = "sdk-js")]
                Source::Plugin(index)=>{
                    let (id,name,_)=plugin_sources[index];
                    (name,format!("quota-plugin-{id}"),crate::tr!("{name} · 插件", "{name} · Plugin";),plugin_quota_colors())
                },
            };
            let x=59.0+column as f32*99.0;let on=start+column==pos;let color=colors[0];
            let(r,b)=crate::paint::capsule(c,x,30.0,94.0,21.0,&hit,if on{Color32::from_rgb(color.r()/5,color.g()/5,color.b()/5)}else{Color32::BLACK},theme::BTN_HOVER);
            let text=b.fit(name,10.5,W::Regular,84.0);
            b.text(x+47.0,45.0,&text,10.5,W::Regular,if on{colors[1]}else{theme::GRAY},H::Center);
            if r.on_hover_text(tip).clicked(){picked=Some(start+column);}
        }
        if let Some(index)=picked{
            match sources[index]{
                Source::Account(i)=>{
                    #[cfg(feature = "sdk-js")]
                    {self.quota.selected_plugin=None;}
                    self.quota.config.selected=self.quota.config.accounts[i].id.clone();
                    self.quota.config.save();
                },
                #[cfg(feature = "sdk-js")]
                Source::Plugin(i)=>{self.quota.selected_plugin=Some((plugin_sources[i].0.to_owned(),self.quota.config.selected.clone()));},
            }
        }
        let selected=match sources[pos]{
            Source::Account(index)=>index,
            #[cfg(feature = "sdk-js")]
            Source::Plugin(index)=>{
                let (_,name,quota)=plugin_sources[index];
                draw_plugin_quota(c,name,quota);
                return;
            },
        };
        let a=&self.quota.config.accounts[selected];let result=self.quota.rows.get(&a.id);let snapshot=result.and_then(|r|r.as_ref().ok());
        let colors=accent_colors(&self.quota.config,a);
        if let Some(s)=snapshot.filter(|s|s.at>0){
            if let Some(at)=chrono::DateTime::from_timestamp(s.at,0){
                let at=at.with_timezone(&chrono::Local);let time=at.format(if at.date_naive()==chrono::Local::now().date_naive(){"%H:%M"}else{"%m/%d %H:%M"}).to_string();
                let busy=self.quota.busy.contains(&a.id);let stale=self.quota.stale.get(&a.id);
                let status=if busy{format!("{} · {time}",if a.provider==Provider::Claude{crate::tr!("读取中…", "Reading…")}else{crate::tr!("正在更新…", "Updating…")})}
                    else if stale.map(String::as_str)==Some(quota::KIMI_RELOGIN){crate::tr!("上次记录 · 请在 Kimi Code 重新登录", "Last record · Sign in again in Kimi Code").to_owned()}
                    else if stale.is_some(){crate::tr!("上次记录 · {time}", "Last record · {time}";)}
                    else if a.provider==Provider::Claude{crate::tr!("本地记录 · {time}", "Local record · {time}";)}
                    else if let Some(wallet)=&s.wallet{let b=wallet.primary();if wallet.balances.len()>1{let other=wallet.balances.iter().find(|other|other.currency!=b.currency).unwrap();crate::tr!("另有 {} {} · {time}", "Plus {} {} · {time}";other.currency,other.full(other.total))}else{crate::tr!("{} · {time} 更新", "{} · updated {time}";b.currency)}}
                    else{crate::tr!("{time} 更新", "Updated {time}";)};
                let x=if a.provider.balance(){125.0}else{157.0};let width=357.0-x;let y=154.0;
                c.centered_text(x,y,&c.fit(&status,10.0,W::Regular,width),10.0,W::Regular,if stale.is_some()&&!busy{Color32::from_rgb(255,166,77)}else{theme::DIM},H::Left);
                let tooltip=match stale{
                    Some(reason) if !busy=>crate::tr!("上次记录 · {time}\n{reason}", "Last record · {time}\n{reason}";),
                    Some(reason)=>format!("{status}\n{reason}"),None=>status,
                };
                c.hit(x,y-6.0,width,8.0,("quota-update-time",&a.id)).on_hover_text(tooltip);
            }
        }
        if a.provider==Provider::WorkBuddy{
            logo(c,a.provider,85.0,105.0,44.0);
            if let Some(credits)=snapshot.and_then(|s|s.credits.as_ref()){
                c.text(125.0,81.0,crate::tr!("可用积分", "Available credits"),10.5,W::Regular,theme::GRAY,H::Left);
                c.text(125.0,107.0,&credits.full(),23.0,W::Semibold,theme::WHITE,H::Left);
                let detail=if let Some(reason)=self.quota.stale.get(&a.id){reason.clone()}else{credits.packages.iter().map(|(label,n)|format!("{label} {n}")).collect::<Vec<_>>().join(" · ")};c.text(125.0,131.0,&c.fit(&detail,10.0,W::Regular,225.0),10.0,W::Regular,theme::GRAY,H::Left);
            }else{let text=result.and_then(|r|r.as_ref().err()).map(String::as_str).unwrap_or(crate::tr!("正在查询积分…", "Checking credits…"));for(i,line)in c.wrap(text,11.0,W::Regular,226.0,3).iter().enumerate(){c.text(125.0,92.0+i as f32*17.0,line,11.0,W::Regular,theme::GRAY,H::Left);}}
            usage_spark(c,&self.quota,&a.id,250.0,94.0,105.0,10.0,colors[0]);
            return;
        }
        if a.provider==Provider::DeepSeek{
            deepseek_badge(c,self.quota_badge_skin(),85.0,105.0,50.0);
            if let Some(s)=snapshot{
                if let Some(wallet)=&s.wallet{
                    let b=wallet.primary();
                    c.text(125.0,81.0,if wallet.available{crate::tr!("可用余额", "Available balance")}else{crate::tr!("余额不可用", "Balance unavailable")},10.5,W::Regular,theme::GRAY,H::Left);
                    let amount=b.full(b.total);let size=(23.0*145.0/c.text_w(&amount,23.0,W::Semibold).max(145.0)).min(23.0);
                    c.text(125.0,109.0,&amount,size,W::Semibold,if !wallet.available{Color32::from_rgb(255,166,77)}else{theme::WHITE},H::Left);
                    for (y,label,value) in [(90.0,crate::tr!("充值", "Paid"),b.topped_up),(118.0,crate::tr!("赠送", "Bonus"),b.granted)]{
                        c.text(281.0,y,label,10.0,W::Regular,theme::GRAY,H::Left);
                        let text=b.full(value);let size=10.0*54.0/c.text_w(&text,10.0,W::Semibold).max(54.0);c.text(357.0,y,&text,size,W::Semibold,theme::WHITE,H::Right);
                    }
                }
            }else{let text=if self.quota.busy.contains(&a.id){crate::tr!("正在更新余额…", "Updating balance…")}else{result.and_then(|r|r.as_ref().err()).map(String::as_str).unwrap_or(crate::tr!("等待更新余额", "Waiting for balance"))};for (i,line) in c.wrap(text,11.0,W::Regular,226.0,3).iter().enumerate(){c.text(125.0,92.0+i as f32*17.0,line,11.0,W::Regular,theme::GRAY,H::Left);}}
            usage_spark(c,&self.quota,&a.id,250.0,128.0,105.0,10.0,colors[0]);
            return;
        }
        if a.provider.relay(){
            account_logo(c,a.provider,self.quota.config.relay_icon(a),85.0,105.0,44.0);
            if let Some(q)=snapshot.and_then(|s|s.relay.as_ref()){
                if let Some(amount)=q.primary(){
                    let exhausted=amount.remaining.is_some_and(|n|n<=0.0)&&!amount.unlimited;
                    let title=if matches!(amount.scope,quota::relay::Scope::Account){if amount.label=="账户余额"{crate::tr!("账户余额", "Account balance").into()}else{crate::tr!("账户剩余额度", "Remaining account quota").into()}}else if amount.label=="剩余额度"{crate::tr!("剩余额度", "Remaining quota").into()}else{crate::tr!("{}剩余", "{} remaining";quota::display_label(&amount.label))};
                    c.text(125.0,78.0,&c.fit(&title,11.0,W::Semibold,176.0),11.0,W::Semibold,theme::GRAY,H::Left);
                    let value=amount.remaining_text();let size=23.0*(225.0/c.text_w(&value,23.0,W::Semibold).max(225.0));
                    c.text(125.0,109.0,&value,size,W::Semibold,if exhausted{Color32::from_rgb(255,166,77)}else{theme::WHITE},H::Left);
                    let detail=if exhausted{crate::tr!("{}已用尽", "{} exhausted";quota::display_label(&amount.label))}else if matches!(amount.scope,quota::relay::Scope::Subscription){
                        let reset=snapshot.and_then(|s|s.windows.iter().find(|w|w.label==amount.label)).and_then(|w|w.reset);
                        format!("{} · {}",q.source,reset_text(reset,&chrono::Local::now()))
                    }else{crate::tr!("{} · 以站点返回单位为准", "{} · Units reported by the site";q.source)};
                    c.text(125.0,132.0,&c.fit(&detail,10.5,W::Regular,225.0),10.5,W::Regular,if exhausted{Color32::from_rgb(255,166,77)}else{theme::GRAY},H::Left);
                }else{
                    c.text(125.0,78.0,crate::tr!("账户余额与套餐额度", "Balance and plan quota"),11.0,W::Semibold,theme::GRAY,H::Left);
                    c.text(125.0,109.0,q.unavailable_text(),18.0,W::Semibold,theme::WHITE,H::Left);
                    c.text(125.0,132.0,if a.provider==Provider::NewApi{crate::tr!("请检查查询模板或账户查询权限", "Check your query template or account permissions")}else{crate::tr!("请到站点查看账户余额或套餐", "See the site for balance or plan details")},10.5,W::Regular,theme::GRAY,H::Left);
                }
                if c.hit(310.0,60.0,47.0,22.0,("relay-details",&a.id)).on_hover_text(crate::tr!("查看全部周期与额度", "View all periods and quotas")).clicked(){
                    self.quota.detail_account=Some(a.id.clone());self.settings_tab=11;self.open_settings();
                }
                c.text(355.0,77.0,crate::tr!("明细 ›", "Details ›"),10.0,W::Regular,theme::GRAY,H::Right);
            }else{
                let text=result.and_then(|r|r.as_ref().err()).map(String::as_str).unwrap_or(crate::tr!("等待更新额度", "Waiting for quota"));
                for(i,line)in c.wrap(text,11.0,W::Regular,226.0,3).iter().enumerate(){c.text(125.0,99.0+i as f32*17.0,line,11.0,W::Regular,theme::GRAY,H::Left);}
            }
            return;
        }
        if a.provider.api_key()||matches!(a.provider,Provider::Doubao|Provider::Antigravity){
            let antigravity=a.provider==Provider::Antigravity;
            let label=match snapshot.map(|s|s.plan.as_str()).filter(|s|!s.is_empty()){Some(plan)=>format!("{} · {plan}",a.provider.display_name()),None=>a.provider.display_name().into()};
            c.text(157.0,64.0,&c.fit(&label,12.0,W::Semibold,145.0),12.0,W::Semibold,theme::WHITE,H::Left);
            if let Some(snapshot)=snapshot{
                let main=if antigravity{snapshot.antigravity_windows()}else{
                    let mut main=snapshot.windows.iter().collect::<Vec<_>>();
                    main.sort_by(|a,b|a.remaining.total_cmp(&b.remaining));main
                };
                let meter;
                let ring_snapshot=if antigravity{snapshot}else{
                    meter=Snapshot{windows:main.iter().take(2).map(|w|(**w).clone()).collect(),..Default::default()};
                    &meter
                };
                ring(c,a,Some(ring_snapshot),103.0,105.0,70.0,colors);
                let displayed=ring_snapshot.rings();
                let mut rows=if antigravity{main.iter().take(3).copied().collect()}
                    else{snapshot.windows.iter().chain(snapshot.extra.iter()).take(3).collect::<Vec<_>>()};
                if antigravity&&rows.is_empty(){
                    let status=antigravity_status(snapshot);
                    for (i,line) in c.wrap(status,12.0,W::Regular,197.0,2).iter().enumerate(){
                        c.text(157.0,105.0+i as f32*17.0,line,12.0,W::Regular,theme::GRAY,H::Left);
                    }
                }
                if let Some(limit)=main.first(){
                    if rows.len()==3&&!rows.contains(limit){rows[2]=limit;}
                    let exhausted=limit.remaining<=0.0;
                    let label=if exhausted{crate::tr!("{}已用尽", "{} exhausted";quota::display_label(&limit.label))}else{crate::tr!("{}剩余", "{} remaining";quota::display_label(&limit.label))};
                    c.text(103.0,153.0,&c.fit(&label,9.0,W::Regular,96.0),9.0,W::Regular,if exhausted{Color32::from_rgb(255,166,77)}else{theme::GRAY},H::Center);
                }
                let now=chrono::Local::now();
                for (i,w) in rows.iter().enumerate(){
                    let y=83.0+i as f32*23.0;let color=if w.remaining<=0.0{Color32::from_rgb(255,166,77)}else{displayed.iter().position(|v|**v==**w).map(|slot|colors[slot]).unwrap_or(theme::GRAY)};
                    c.circle(159.0,y-4.0,2.5,color);
                    c.text(168.0,y,&c.fit(&w.display_label(),11.0,W::Semibold,114.0),11.0,W::Semibold,theme::WHITE,H::Left);
                    let value=if antigravity{w.value_text()}else{format!("{:.0}%",w.remaining)};
                    c.text(355.0,y,&value,17.0,W::Semibold,if w.remaining<=0.0{color}else{theme::WHITE},H::Right);
                    c.text(168.0,y+12.0,&c.fit(&reset_text(w.reset,&now),9.0,W::Regular,187.0),9.0,W::Regular,theme::GRAY,H::Left);
                }
                let details=c.hit(309.0,51.0,48.0,20.0,("api-quota-details",&a.id)).on_hover_text(snapshot_details(snapshot)).clicked();
                c.text(355.0,64.0,crate::tr!("明细 ›", "Details ›"),10.0,W::Regular,theme::GRAY,H::Right);
                if details{self.quota.detail_account=Some(a.id.clone());self.settings_tab=11;self.open_settings();}
            }else{
                logo(c,a.provider,103.0,105.0,40.0);
                let text=if antigravity&&self.quota.busy.contains(&a.id){crate::tr!("正在更新额度…", "Updating quota…")}
                    else{result.and_then(|r|r.as_ref().err()).map(String::as_str).unwrap_or(crate::tr!("等待更新额度", "Waiting for quota"))};
                for(i,line)in c.wrap(text,11.0,W::Regular,197.0,3).iter().enumerate(){c.text(157.0,96.0+i as f32*17.0,line,11.0,W::Regular,theme::GRAY,H::Left);}
                if antigravity{
                    let details=c.hit(309.0,51.0,48.0,20.0,("antigravity-details",&a.id)).on_hover_text(crate::tr!("打开 Antigravity 额度设置", "Open Antigravity quota settings")).clicked();
                    c.text(355.0,64.0,crate::tr!("设置 ›", "Settings ›"),10.0,W::Regular,theme::GRAY,H::Right);
                    if details{self.quota.detail_account=Some(a.id.clone());self.settings_tab=11;self.open_settings();}
                }
            }
            return;
        }
        ring(c,a,snapshot,103.0,105.0,70.0,colors);
        let raw_plan=snapshot.map(|s|s.plan.as_str()).unwrap_or_default();let plan=match raw_plan{"pro"|"prolite"|"pro_lite"=>"Pro","plus"=>"Plus","free"=>"Free","team"|"business"=>"Business","enterprise"=>"Enterprise",other=>other};let label=if a.provider==Provider::Claude{crate::tr!("Claude · 本地记录", "Claude · Local record").into()}else if plan.is_empty(){a.provider.display_name().to_owned()}else{format!("{} · {}",a.provider.display_name(),plan)};
        let title=c.fit(&label,12.0,W::Semibold,145.0);
        c.text(157.0,64.0,&title,12.0,W::Semibold,theme::WHITE,H::Left);
        // 走势放在账号名与「剩余」之间：下方数字要占满整行，纵向没有空间。
        let title_end=157.0+c.text_w(&title,12.0,W::Semibold)+8.0;
        if title_end<268.0{usage_spark(c,&self.quota,&a.id,title_end,56.0,292.0-title_end,10.0,colors[0]);}
        if let Some(s)=snapshot{
            let windows=s.rings();let now=chrono::Local::now();
            if windows.len()==1{
                let w=windows[0];c.text(157.0,103.0,&crate::tr!("{}剩余", "{} remaining";w.display_label()),12.0,W::Semibold,theme::WHITE,H::Left);
                if let Some(amount)=&w.amount{let text=crate::tr!("{} 点", "{} credits";amount.full());let available=355.0-157.0-c.text_w(&crate::tr!("{}剩余", "{} remaining";w.display_label()),12.0,W::Semibold)-8.0;let size=12.5*(available/c.text_w(&text,12.5,W::Semibold).max(available));c.text(355.0,103.0,&text,size,W::Semibold,theme::WHITE,H::Right);}
                let reset=quota_reset_text(s,w,&now);c.text(157.0,124.0,&c.fit(&reset,11.0,W::Regular,197.0),11.0,W::Regular,theme::GRAY,H::Left);
            }else{
                c.text(355.0,64.0,crate::tr!("剩余", "Remaining"),10.5,W::Regular,theme::GRAY,H::Right);
                for (i,w)in windows.iter().enumerate(){
                    let y=86.0+i as f32*35.0;c.circle(159.0,y-4.0,2.5,colors[i]);
                    c.text(168.0,y,&w.display_label(),11.5,W::Semibold,theme::WHITE,H::Left);
                    let reset=quota_reset_text(s,w,&now);
                    c.text(168.0,y+17.0,&c.fit(&reset,11.0,W::Regular,185.0),11.0,W::Regular,theme::GRAY,H::Left);
                    c.centered_text(355.0,y+4.0,&w.value_text(),if w.amount.is_some(){13.0}else{22.0},W::Semibold,theme::WHITE,H::Right);
                }
            }
        }else{let message=if self.quota.busy.contains(&a.id){crate::tr!("正在更新额度…", "Updating quota…")}else{result.and_then(|r|r.as_ref().err()).map(String::as_str).unwrap_or(crate::tr!("等待更新额度", "Waiting for quota"))};for(i,line)in c.wrap(message,11.0,W::Regular,197.0,2).iter().enumerate(){c.text(157.0,103.0+i as f32*17.0,line,11.0,W::Regular,theme::GRAY,H::Left);}}
    }
    fn quota_open_connection(&mut self,id:Option<String>){
        if self.quota.kiro_connecting.is_some()||self.quota.api_connecting.is_some()||self.quota.workbuddy_connecting.is_some()||self.quota.deepseek_connecting.is_some()||self.quota.gemini_connecting.is_some()||self.quota.doubao_connecting.is_some()||self.quota.login.is_some(){self.quota.connect_open=true;return;}
        self.quota.note.clear();self.quota.api_key.clear();self.quota.deepseek_key.clear();self.quota.gemini_cookie.clear();self.quota.doubao_cookie.clear();self.quota.source.clear();self.quota.alias.clear();
        self.quota.gemini_email.clear();
        self.quota.relay_manual=id.is_some();
        self.quota.relay_user_token=false;self.quota.relay_user_id.clear();
        self.quota.relay_script.clear();self.quota.relay_access_token.clear();
        if let Some(a)=id.as_ref().and_then(|id|self.quota.config.accounts.iter().find(|a|&a.id==id)){
            self.quota.provider=a.provider;self.quota.alias=a.alias.clone();
            if a.provider==Provider::ZCode{self.quota.provider=Provider::Glm;}else{self.quota.source=a.source.to_string_lossy().into();}
            if let Some(user_id)=quota::api::new_api_user_id(a){self.quota.relay_user_token=true;self.quota.relay_user_id=user_id;}
            if let Some(c)=quota::api::custom_credentials(a){self.quota.relay_script=c.script;self.quota.api_key=c.api_key;self.quota.relay_access_token=c.access_token;self.quota.relay_user_id=c.user_id;}
            if a.provider==Provider::Gemini{self.quota.gemini_email=quota::gemini::address(a).unwrap_or_default();}
        }
        if self.quota.provider==Provider::RelayCustom&&self.quota.relay_script.is_empty(){self.quota.relay_script=quota::relay::script::DEFAULT_SCRIPT.into();}
        self.quota.connect_target=id;self.quota.connect_open=true;
    }
    fn quota_remove_account(&mut self,id:&str){
        if let Some(a)=self.quota.config.accounts.iter().find(|a|a.id==id&&(a.provider.api_key()||a.provider==Provider::Doubao)).cloned(){
            if a.provider.api_key(){if let Some(slot)=&a.slot{if let Err(error)=quota::api::queue_cleanup(slot){self.quota.note=error;return;}}}
            let mut candidate=self.quota.config.clone();candidate.accounts.retain(|a|a.id!=id);candidate.colors.remove(id);candidate.relay_icons.remove(id);
            if candidate.selected==id{candidate.selected=candidate.accounts.iter().find(|a|a.enabled).map(|a|a.id.clone()).unwrap_or_default();}
            if let Err(error)=candidate.save_checked(){self.quota.note=error;return;}
            self.quota.config=candidate;self.quota.rows.remove(id);self.quota.stale.remove(id);self.quota.busy.remove(id);self.quota.save_snapshots();self.quota.usage.forget(id);self.quota.save_usage();
            #[cfg(feature = "sdk-js")]
            self.plugins.revoke_removed_quota_account(id);
            self.quota.note=match if a.provider==Provider::Doubao{quota::doubao::forget(&a)}else{quota::api::cleanup_pending(&self.quota.config)}{Ok(())=>crate::tr!("账号已移除", "Account removed").into(),Err(error)=>error};return;
        }
        if let Some(a)=self.quota.config.accounts.iter().find(|a|a.id==id){match a.provider{Provider::GrokBot=>quota::grok::forget(a),Provider::Gemini=>quota::gemini::forget(a),Provider::DeepSeek=>quota::deepseek::forget(a),Provider::WorkBuddy=>quota::workbuddy::forget(a),_=>{}}}
        self.quota.config.accounts.retain(|a|a.id!=id);self.quota.config.colors.remove(id);self.quota.rows.remove(id);self.quota.stale.remove(id);self.quota.busy.remove(id);self.quota.save_snapshots();self.quota.usage.forget(id);self.quota.save_usage();
        #[cfg(feature = "sdk-js")]
        self.plugins.revoke_removed_quota_account(id);
        if self.quota.config.selected==id{self.quota.config.selected=self.quota.config.accounts.first().map(|a|a.id.clone()).unwrap_or_default();}
    }
    pub(crate) fn quota_settings(&mut self,ui:&mut egui::Ui){
        let before=self.quota.config.clone();
        // 「开启 AI 额度」并入页面管理的模块开关；「收起时显示常驻账号」在页面管理的岛上显示里。
        ui.horizontal_wrapped(|ui|{
            if ui.button(crate::tr!("＋ 添加账号", "＋ Add account")).clicked(){self.quota_open_connection(None);}
            if ui.button(crate::tr!("识别本机账号", "Find local accounts")).clicked(){self.quota.note=self.quota.config.discover().message();}
            if ui.add_enabled(self.quota.busy.is_empty(),egui::Button::new(crate::tr!("刷新额度", "Refresh quota"))).clicked(){
                #[cfg(feature = "sdk-js")]
                self.plugins.refresh_quota();
                self.pending.push(Cmd::QuotaRefresh);
            }
        });ui.add_space(8.0);
        let accounts=self.quota.config.accounts.clone();let mut remove=None;let mut connect=None;let mut reorder=None;
        for mut a in accounts{
            let fill=crate::settings_theme::color(ui.ctx(),Color32::from_rgb(35,35,38),Color32::WHITE);
            let row=egui::Frame::new().fill(fill).corner_radius(10).inner_margin(egui::Margin::symmetric(16,12)).show(ui,|ui|{
                ui.set_width((ui.available_width()-1.0).max(0.0));ui.spacing_mut().item_spacing.y=6.0;
                ui.push_id(a.id.clone(),|ui|{
                    let result=self.quota.rows.get(&a.id);let snapshot=result.and_then(|r|r.as_ref().ok());let error=self.quota.stale.get(&a.id).or_else(||result.and_then(|r|r.as_ref().err()));
                    // 收起时一行：图标、名称、额度摘要和状态；点开才显示改名、监控、颜色等设置。
                    let open_id=egui::Id::new(("quota-account-open",a.id.clone()));
                    let mut open=ui.ctx().data(|d|d.get_temp::<bool>(open_id)).unwrap_or(false)||self.quota.detail_account.as_deref()==Some(a.id.as_str());
                    ui.horizontal(|ui|{
                        ui.add(egui::Label::new("::").sense(egui::Sense::drag())).on_hover_text(crate::tr!("拖动调整账号顺序", "Drag to reorder accounts")).dnd_set_drag_payload(a.id.clone());
                        let (rect,_)=ui.allocate_exact_size(egui::vec2(26.0,28.0),egui::Sense::hover());let c=Card::new(ui,rect.min,ui.clip_rect());
                        let icon=self.quota.config.relay_icon(&a);
                        if icon!=RelayIcon::Key{account_logo(&c,a.provider,icon,13.0,14.0,24.0);}
                        else if a.provider==Provider::DeepSeek{deepseek_badge(&c,if ui.visuals().dark_mode{crate::model::Skin::Classic}else{crate::model::Skin::GlassLight},13.0,14.0,26.0);}
                        else if matches!(a.provider,Provider::ZCode|Provider::Kiro){logo(&c,a.provider,13.0,14.0,26.0);}
                        else{c.circle(13.0,14.0,13.0,crate::paint::mix(accent_colors(&self.quota.config,&a)[0],Color32::BLACK,0.75));logo(&c,a.provider,13.0,14.0,20.0);}
                        ui.label(egui::RichText::new(if a.provider.relay(){crate::tr!("中转站", "API relay")}else{a.provider.display_name()}).strong());
                        if !a.alias.is_empty(){ui.label(egui::RichText::new(format!("· {}",a.alias)).color(ui.visuals().weak_text_color()));}
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                            if ui.button(if open{crate::tr!("收起", "Collapse")}else{crate::tr!("详情", "Details")}).clicked(){open=!open;}
                            if a.pinned{ui.label(egui::RichText::new(crate::tr!("常驻", "Pinned")).size(11.0).color(ui.visuals().weak_text_color()));}
                            let warn=crate::settings_theme::color(ui.ctx(),Color32::from_rgb(231,175,108),Color32::from_rgb(151,94,28));
                            if a.provider==Provider::ZCode{ui.label(egui::RichText::new(crate::tr!("需要重新连接", "Reconnect required")).size(11.5).color(warn));}
                            else if !a.enabled{ui.label(egui::RichText::new(crate::tr!("已暂停", "Paused")).size(11.5).color(ui.visuals().weak_text_color()));}
                            else if error.is_some(){ui.label(egui::RichText::new(crate::tr!("需要处理", "Needs attention")).size(11.5).color(warn));}
                            else if let Some(s)=snapshot{ui.label(egui::RichText::new(quota_summary(s)).size(11.5));}
                            else{ui.label(egui::RichText::new(if self.quota.busy.contains(&a.id){crate::tr!("正在查询…", "Checking…")}else{crate::tr!("等待更新", "Waiting to update")}).size(11.5).color(ui.visuals().weak_text_color()));}
                        });
                    });
                    ui.ctx().data_mut(|d|d.insert_temp(open_id,open));
                    if open {
                    ui.horizontal(|ui|{
                        ui.label(egui::RichText::new(crate::tr!("名称", "Name")).size(12.0));
                        // 从右往左排：按钮先靠右放好，名称输入框占用剩余宽度，按钮再宽也不会顶出卡片。
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                            if ui.add_enabled(self.quota.api_connecting.is_none()&&self.quota.workbuddy_connecting.is_none()&&self.quota.deepseek_connecting.is_none()&&self.quota.gemini_connecting.is_none()&&self.quota.doubao_connecting.is_none()&&self.quota.login.is_none(),egui::Button::new(crate::tr!("移除", "Remove"))).clicked(){remove=Some(a.id.clone());}
                            if ui.selectable_label(self.quota.config.selected==a.id,crate::tr!("当前", "Current")).clicked(){
                                #[cfg(feature = "sdk-js")]
                                {self.quota.selected_plugin=None;}
                                self.quota.config.selected=a.id.clone();
                            }
                            ui.add_sized([ui.available_width().max(55.0),26.0],egui::TextEdit::singleline(&mut a.alias).hint_text(crate::tr!("账号名称", "Account name"))).on_hover_text(crate::tr!("直接修改账号名称", "Edit the account name"));
                        });
                    });
                    if a.provider.relay(){
                        let previous=self.quota.config.relay_icon(&a);
                        let mut icon=previous;
                        relay_icon_picker(ui,a.provider,&mut icon);
                        if icon!=previous{self.quota.config.set_relay_icon(&a,icon);}
                    }
                    if let Some(s)=snapshot{
                        if a.provider.api_key()||matches!(a.provider,Provider::Doubao|Provider::Antigravity){ui.label(snapshot_details(s));}else if let Some(credits)=&s.credits{ui.horizontal_wrapped(|ui|{ui.label(egui::RichText::new(crate::tr!("可用积分", "Available credits")).size(11.0).color(ui.visuals().weak_text_color()));ui.label(egui::RichText::new(credits.full()).size(20.0).strong());ui.label(egui::RichText::new(credits.packages.iter().map(|(label,n)|format!("{label} {n}")).collect::<Vec<_>>().join(" · ")).size(11.0).color(ui.visuals().weak_text_color()));});}else if let Some(wallet)=&s.wallet{
                            ui.horizontal_wrapped(|ui|{
                                ui.label(egui::RichText::new(if wallet.available{crate::tr!("可用余额", "Available balance")}else{crate::tr!("余额不可用", "Balance unavailable")}).size(11.0).color(ui.visuals().weak_text_color()));
                                ui.label(egui::RichText::new(wallet.primary().full(wallet.primary().total)).size(20.0).strong());
                                ui.label(egui::RichText::new(crate::tr!("充值 {} · 赠送 {}", "Paid {} · Bonus {}";wallet.primary().full(wallet.primary().topped_up),wallet.primary().full(wallet.primary().granted))).size(11.0).color(ui.visuals().weak_text_color()));
                            });
                        }else if let Some(details)=&s.kiro{
                            if details.pools.len()>1{if let Some(window)=s.windows.first(){ui.label(crate::tr!("{}：{} 点", "{}: {} credits";window.display_label(),window.value_text()));}}
                            ui.label(egui::RichText::new(kiro_details(s)).size(11.0));
                        }else{
                            let windows=s.rings();let count=windows.len().max(1);let width=(ui.available_width()-12.0*(count-1) as f32)/count as f32;
                            ui.horizontal_top(|ui|{ui.spacing_mut().item_spacing.x=12.0;for window in windows{ui.allocate_ui_with_layout(egui::vec2(width,30.0),egui::Layout::top_down(egui::Align::Min),|ui|{
                                ui.horizontal(|ui|{ui.label(egui::RichText::new(crate::tr!("{}  剩余 {}", "{}  {} left";window.display_label(),window.value_text())).size(11.0));});
                                ui.add(egui::ProgressBar::new((window.remaining/100.0).clamp(0.0,1.0)).desired_width(width).desired_height(3.0).fill(accent_colors(&self.quota.config,&a)[0]));
                            });}});
                        }
                    }
                    usage_stats(ui,&self.quota,&a,accent_colors(&self.quota.config,&a)[0]);
                    if a.provider==Provider::ZCode{ui.add(egui::Label::new(quota::ZCODE_RECONNECT).wrap());}
                    else if !a.enabled{ui.label(egui::RichText::new(crate::tr!("已暂停监控", "Monitoring paused")).size(11.0).color(ui.visuals().weak_text_color()));}
                    else if let Some(error)=error{ui.add(egui::Label::new(egui::RichText::new(error).size(11.0).color(crate::settings_theme::color(ui.ctx(),Color32::from_rgb(231,175,108),Color32::from_rgb(151,94,28)))).wrap());}
                    else if snapshot.is_none(){ui.label(egui::RichText::new(if self.quota.busy.contains(&a.id){crate::tr!("正在查询额度…", "Checking quota…")}else{crate::tr!("等待更新", "Waiting to update")}).size(11.0).color(ui.visuals().weak_text_color()));}
                    ui.horizontal_wrapped(|ui|{
                        ui.checkbox(&mut a.enabled,crate::tr!("监控", "Monitor"));ui.checkbox(&mut a.pinned,crate::tr!("常驻岛上", "Pin on island"));
                        if a.provider!=Provider::ZCode&&ui.add_enabled(!self.quota.busy.contains(&a.id),egui::Button::new(if error.is_some(){crate::tr!("重试", "Retry")}else{crate::tr!("刷新", "Refresh")})).clicked(){self.pending.push(Cmd::QuotaRefresh);}
                        if ui.button(crate::tr!("重新连接", "Reconnect")).clicked(){connect=Some(a.id.clone());}
                        if a.provider==Provider::Antigravity{
                            if let Some(url)=snapshot.and_then(|s|s.antigravity.as_ref()).and_then(|d|d.mode).and_then(|m|m.url()){
                                if ui.button(crate::tr!("查看官方用量", "Official usage")).clicked(){self.pending.push(Cmd::OpenUrl(url.into()));}
                            }else if error.is_some_and(|message|matches!(message.as_str(),quota::antigravity::CLI_MISSING|quota::antigravity::CLI_OLD|quota::antigravity::CLI_UNTRUSTED)){
                                if ui.button(crate::tr!("安装或更新 CLI", "Install or update CLI")).clicked(){self.pending.push(Cmd::OpenUrl(quota::antigravity::INSTALL_URL.into()));}
                            }
                        }
                        if let Some(s)=snapshot{let time=chrono::DateTime::from_timestamp(s.at,0).map(|at|at.with_timezone(&chrono::Local).format(if a.provider==Provider::Claude{crate::tr!("%m-%d %H:%M 本地记录", "Local record %m-%d %H:%M")}else{crate::tr!("%H:%M 更新", "Updated %H:%M")}).to_string()).unwrap_or_default();ui.label(egui::RichText::new(time).size(10.0).color(ui.visuals().weak_text_color()));}
                    });
                    if !a.provider.balance(){
                        let mut color=self.quota.config.colors.get(&a.id).copied().unwrap_or_default();color_picker(ui,a.provider,&mut color);
                        if color==Accent::Brand{self.quota.config.colors.remove(&a.id);}else{self.quota.config.colors.insert(a.id.clone(),color);}
                    }
                    if a.provider==Provider::Claude{
                        ui.separator();ui.label(egui::RichText::new(crate::tr!("本地读取说明", "About local records")).size(12.0).strong());
                        ui.add(egui::Label::new(egui::RichText::new(claude_local_notice()).size(12.0).color(crate::settings_theme::color(ui.ctx(),Color32::from_gray(180),Color32::from_gray(75)))).wrap());
                        claude_disclaimer(ui);
                    }
                    }
                });
            });
            if self.quota.detail_account.as_deref()==Some(a.id.as_str()){
                row.response.scroll_to_me(Some(egui::Align::Min));self.quota.detail_account=None;
            }
            if row.response.dnd_hover_payload::<String>().is_some(){ui.painter().rect_stroke(row.response.rect,10,egui::Stroke::new(2.0,ui.visuals().selection.bg_fill),egui::StrokeKind::Inside);}
            if let Some(from)=row.response.dnd_release_payload::<String>(){reorder=Some(((*from).clone(),a.id.clone()));}
            if let Some(account)=self.quota.config.accounts.iter_mut().find(|account|account.id==a.id){*account=a;}
            ui.add_space(8.0);
        }
        if let Some((from,to))=reorder{self.quota.config.move_account(&from,&to);}
        if let Some(id)=remove{self.quota_remove_account(&id);}
        if let Some(id)=connect{self.quota_open_connection(Some(id));}
        if !self.quota.connect_open&&!self.quota.note.is_empty(){ui.add_space(8.0);ui.label(egui::RichText::new(&self.quota.note).size(12.0).color(ui.visuals().weak_text_color()));}
        self.quota_connect_window(ui.ctx());
        if before!=self.quota.config{self.quota.config.save();}
    }
    fn quota_connect_window(&mut self,ctx:&egui::Context){
        if !self.quota.connect_open{return;}let mut open=true;
        let title=if self.quota.connect_target.is_some(){crate::tr!("重新连接账号", "Reconnect account")}else{crate::tr!("添加账号", "Add account")};
        // 与设置页其他弹窗同一套外观：卡片底色、大圆角、标题栏右侧关闭。
        egui::Window::new(title).id(egui::Id::new("quota-connect-window")).title_bar(false).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO).default_width(440.0).frame(crate::extras::settings_modal_frame(ctx)).show(ctx,|ui|{
            // 套用设置页的按钮、输入框和分隔线样式，和其他弹窗一致。
            crate::extras::settings_apply_style(ui);
            if crate::extras::settings_modal_title(ui,title){open=false;}
            ui.set_max_width(440.0);ui.style_mut().wrap_mode=Some(egui::TextWrapMode::Wrap);ui.spacing_mut().item_spacing.y=9.0;ui.visuals_mut().override_text_color=Some(crate::settings_theme::color(ctx,Color32::from_gray(225),Color32::from_gray(35)));
            if self.quota.provider==Provider::RelayCustom{ui.set_min_height((ctx.screen_rect().height()-160.0).clamp(260.0,560.0));}
            egui::ScrollArea::vertical().max_height(if self.quota.provider==Provider::RelayCustom{(ctx.screen_rect().height()-140.0).clamp(260.0,640.0)}else{460.0}).show(ui,|ui|{
            let previous_provider=self.quota.provider;
            let mut group=connection_group(self.quota.provider);
            ui.add_enabled_ui(self.quota.connect_target.is_none()&&self.quota.api_connecting.is_none()&&self.quota.kiro_connecting.is_none()&&self.quota.workbuddy_connecting.is_none()&&self.quota.deepseek_connecting.is_none()&&self.quota.gemini_connecting.is_none()&&self.quota.doubao_connecting.is_none()&&self.quota.login.is_none(),|ui|{
                settings_control_row(ui,crate::tr!("服务", "Service"),56.0,|ui|{egui::ComboBox::from_id_salt("quota-provider").selected_text(connection_name(group)).show_ui(ui,|ui|{
                    for p in Provider::ALL.into_iter().filter(|p|connection_group(*p)==*p){ui.selectable_value(&mut group,p,connection_name(p));}
                }).response});
            });
            if group!=connection_group(previous_provider){self.quota.provider=group;}
            ui.add_enabled_ui((self.quota.connect_target.is_none()||group==Provider::NewApi)&&self.quota.api_connecting.is_none()&&self.quota.kiro_connecting.is_none(),|ui|{
                if group==Provider::NewApi&&!self.quota.relay_user_token{
                    ui.collapsing(crate::tr!("高级设置", "Advanced"),|ui|{
                        settings_control_row(ui,crate::tr!("站点类型", "Site type"),76.0,|ui|{egui::ComboBox::from_id_salt("relay-protocol").selected_text(if self.quota.relay_manual{self.quota.provider.display_name()}else{crate::tr!("自动识别（推荐）", "Auto-detect (recommended)")}).show_ui(ui,|ui|{
                            ui.selectable_value(&mut self.quota.relay_manual,false,crate::tr!("自动识别（推荐）", "Auto-detect (recommended)"));
                            for p in [Provider::RelayGeneral,Provider::NewApi,Provider::Sub2Api,Provider::RelayCustom,Provider::OneApi]{if ui.selectable_label(self.quota.relay_manual&&self.quota.provider==p,p.display_name()).clicked(){self.quota.relay_manual=true;self.quota.provider=p;}}
                        }).response});
                    });
                }
            });
            if previous_provider!=self.quota.provider{
                self.quota.relay_user_token=false;self.quota.relay_user_id.clear();
                self.quota.relay_script=if self.quota.provider==Provider::RelayCustom{quota::relay::script::DEFAULT_SCRIPT.into()}else{String::new()};self.quota.relay_access_token.clear();
                self.quota.doubao_cookie.clear();
                self.quota.api_key.clear();self.quota.deepseek_key.clear();self.quota.note.clear();
                if !(previous_provider.relay()&&self.quota.provider.relay()){self.quota.source.clear();}
            }
            if self.quota.provider==Provider::NewApi{
                ui.add_enabled_ui(self.quota.api_connecting.is_none(),|ui|{
                    let previous=self.quota.relay_user_token;
                    ui.horizontal_wrapped(|ui|{ui.label(crate::tr!("连接方式", "Connection"));ui.selectable_value(&mut self.quota.relay_user_token,false,"API Key");ui.selectable_value(&mut self.quota.relay_user_token,true,crate::tr!("用户 Token（账户余额）", "User token (account balance)"));});
                    if previous!=self.quota.relay_user_token{self.quota.api_key.clear();self.quota.relay_user_id.clear();self.quota.note.clear();}
                });
            }
            settings_control_row(ui,crate::tr!("备注", "Label"),56.0,|ui|{ui.add_sized([ui.available_width(),27.0],egui::TextEdit::singleline(&mut self.quota.alias).vertical_align(egui::Align::Center).hint_text(crate::tr!("例如：个人、工作、备用", "e.g. Personal, Work, Backup")))});
            if self.quota.provider.api_key(){
                let provider=self.quota.provider;
                let user_token=provider==Provider::NewApi&&self.quota.relay_user_token;
                let custom=provider==Provider::RelayCustom;
                ui.label(if custom{crate::tr!("查询脚本和凭据由 Windows 加密保存在本机。", "Windows encrypts and stores the query script and credentials on this device.")}else{crate::tr!("仅查询额度；凭据保存在 Windows 凭据管理器，不写入配置或缓存。", "Reads quota only. Credentials are stored in Windows Credential Manager.")});
                ui.add_enabled_ui(self.quota.api_connecting.is_none(),|ui|{
                    if provider.relay(){
                        if self.quota.connect_target.is_some(){ui.label(crate::tr!("使用已保存的 {} 接口", "Use the saved {} connection";provider.display_name()));}
                        else if !self.quota.relay_manual&&!user_token{ui.label(crate::tr!("自动识别站点类型", "Detect site type automatically"));}
                        ui.label(if custom{crate::tr!("支持粘贴 CC Switch 的 request / extractor 查询脚本。", "You can paste a CC Switch request / extractor script.")}else if user_token{crate::tr!("填写 New API 站点个人设置中的 Access Token 和用户 ID，查询账户余额。", "Enter the access token and user ID from your New API profile to check the balance.")}else{crate::tr!("填写站点网站地址和 API Key，读取站点提供的额度。", "Enter the site address and API key to read quota.")});
                        ui.add_sized([ui.available_width(),27.0],egui::TextEdit::singleline(&mut self.quota.source).hint_text(if custom{crate::tr!("HTTPS 站点或本机 HTTP 地址（可含子目录）", "HTTPS site or local HTTP address (subpaths allowed)")}else{crate::tr!("https://你的站点地址（可含子目录）", "https://your-site (subpaths allowed)")}));
                        if user_token{settings_control_row(ui,crate::tr!("用户 ID", "User ID"),64.0,|ui|{ui.add_sized([ui.available_width(),27.0],egui::TextEdit::singleline(&mut self.quota.relay_user_id).hint_text(crate::tr!("站点个人资料中的数字 ID", "Numeric ID from your site profile")))});}
                    }else if matches!(provider,Provider::MiniMax|Provider::Glm){
                        if !matches!(self.quota.source.as_str(),"cn"|"global"){self.quota.source="cn".into();}
                        ui.horizontal(|ui|{
                            ui.label(crate::tr!("账号地区", "Account region"));ui.selectable_value(&mut self.quota.source,"cn".into(),crate::tr!("中国区", "China"));ui.selectable_value(&mut self.quota.source,"global".into(),crate::tr!("国际区", "Global"));
                            if provider==Provider::Glm&&ui.small_button(crate::tr!("获取密钥", "Get key")).on_hover_text(if self.quota.source=="global"{crate::tr!("打开国际区控制台，选择 Personal Coding Plan", "Open the global console and select Personal Coding Plan")}else{crate::tr!("打开中国区个人编程套餐页，获取套餐 Key", "Open the China coding plan page to get its key")}).clicked(){
                                let url=if self.quota.source=="global"{"https://z.ai/manage-apikey/apikey-list"}else{"https://bigmodel.cn/coding-plan/personal/overview"};
                                self.pending.push(Cmd::OpenUrl(url.into()));
                            }
                        });
                        ui.label(if provider==Provider::Glm{crate::tr!("请填写 Coding Plan 套餐 Key。ZCode 体验额度可在官方客户端查看。", "Enter a Coding Plan key. ZCode trial quota is shown in the official client.")}else{crate::tr!("读取 MiniMax Coding Plan；按量 API 余额暂不包含。", "Shows MiniMax Coding Plan usage. Metered API balance is excluded.")});
                    }else{ui.label(crate::tr!("查询 OpenCode Go 套餐使用率，不查询 Zen 按量余额。", "Shows OpenCode Go plan usage. Zen pay-as-you-go balance is excluded."));}
                    ui.add_sized([ui.available_width(),27.0],egui::TextEdit::singleline(&mut self.quota.api_key).password(true).hint_text(if custom{crate::tr!("API Key（脚本需要时填写）", "API key (if required by the script)")}else if user_token{crate::tr!("粘贴用户 Access Token（非 API Key）", "Paste the user access token")}else{crate::tr!("粘贴 API Key", "Paste API key")}));
                    if custom{
                        ui.collapsing(crate::tr!("其他脚本变量（可选）", "Other script variables (optional)"),|ui|{
                            ui.add_sized([ui.available_width(),27.0],egui::TextEdit::singleline(&mut self.quota.relay_access_token).password(true).hint_text("Access Token"));
                            ui.add_sized([ui.available_width(),27.0],egui::TextEdit::singleline(&mut self.quota.relay_user_id).hint_text(crate::tr!("用户 ID", "User ID")));
                        });
                        ui.label(crate::tr!("查询脚本", "Query script"));
                        ui.add_sized([ui.available_width(),180.0],egui::TextEdit::multiline(&mut self.quota.relay_script).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
                    }
                    if ui.add_enabled((custom||!self.quota.api_key.trim().is_empty())&&(!provider.relay()||!self.quota.source.trim().is_empty())&&(!user_token||!self.quota.relay_user_id.trim().is_empty())&&(!custom||!self.quota.relay_script.trim().is_empty()),egui::Button::new(crate::tr!("验证并连接", "Verify and connect"))).clicked(){
                        self.quota.note.clear();let source=self.quota.source.trim().into();let alias=self.quota.alias.clone();let key=std::mem::take(&mut self.quota.api_key);
                        self.quota.api_connecting=Some(if custom{quota::api::Connect::start_custom(source,alias,quota::relay::script::Credential{script:self.quota.relay_script.clone(),api_key:key,access_token:std::mem::take(&mut self.quota.relay_access_token),user_id:self.quota.relay_user_id.clone()})}else if user_token{quota::api::Connect::start_new_api_user(source,alias,key,self.quota.relay_user_id.clone())}else if provider.relay()&&!self.quota.relay_manual{quota::api::Connect::start_auto(source,alias,key)}else{quota::api::Connect::start(provider,source,alias,key)});
                    }
                });
                if self.quota.api_connecting.is_some(){ui.horizontal(|ui|{ui.spinner();ui.label(crate::tr!("正在验证额度…", "Verifying quota…"));if ui.button(crate::tr!("取消", "Cancel")).clicked(){self.quota.api_connecting=None;self.quota.note=crate::tr!("已取消，未保存密钥", "Canceled. The key was discarded.").into();}});ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));}
            }else if self.quota.provider==Provider::WorkBuddy{
                ui.label(crate::tr!("连接官网个人账号，查看剩余积分。", "Connect your account to see remaining credits."));
                ui.horizontal(|ui|{
                    if ui.button(crate::tr!("打开官网用量页", "Open official usage page")).clicked(){self.pending.push(Cmd::OpenUrl("https://www.codebuddy.cn/profile/usage".into()));}
                    if ui.add_enabled(self.quota.workbuddy_connecting.is_none(),egui::Button::new(crate::tr!("登录并连接", "Sign in and connect"))).clicked(){
                        let expected=self.quota.connect_target.as_ref().and_then(|id|self.quota.config.accounts.iter().find(|a|&a.id==id)).and_then(|a|a.slot.clone());self.quota.note.clear();self.quota.workbuddy_connecting=Some(quota::workbuddy::Connect::start(self.quota.alias.clone(),expected));
                    }
                });
                ui.label(egui::RichText::new(crate::tr!("自动识别本机登录；需要授权时打开默认浏览器。登录状态加密保存在本机。", "Detects an existing local sign-in and opens the default browser when authorization is needed. The session is encrypted locally.")).size(12.0).color(ui.visuals().weak_text_color()));
                if self.quota.workbuddy_connecting.is_some(){ui.horizontal(|ui|{ui.spinner();ui.label(crate::tr!("请在默认浏览器完成官网登录…", "Finish signing in through your default browser…"));if ui.button(crate::tr!("取消", "Cancel")).clicked(){self.quota.workbuddy_connecting=None;self.quota.note=crate::tr!("已取消 WorkBuddy 连接", "WorkBuddy connection canceled").into();}});ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));}
            }else if self.quota.provider==Provider::DeepSeek{
                ui.label(crate::tr!("查询 API 账户余额，密钥仅保存在本机。", "See your API account balance. The key is stored on this device."));
                ui.add_sized([ui.available_width(),27.0],egui::TextEdit::singleline(&mut self.quota.deepseek_key).password(true).hint_text(crate::tr!("粘贴 API Key", "Paste API key")));
                if ui.add_enabled(self.quota.deepseek_connecting.is_none()&&!self.quota.deepseek_key.trim().is_empty(),egui::Button::new(crate::tr!("验证并连接", "Verify and connect"))).clicked(){self.quota.note.clear();self.quota.deepseek_connecting=Some(quota::deepseek::Connect::start(self.quota.alias.clone(),std::mem::take(&mut self.quota.deepseek_key)));}
                if self.quota.deepseek_connecting.is_some(){ui.spinner();ui.label(crate::tr!("正在连接 DeepSeek…", "Connecting to DeepSeek…"));ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));}
            }else if self.quota.provider==Provider::Gemini{
                ui.label(egui::RichText::new(crate::tr!("读取 Gemini 网页的 5 小时与每周额度。", "Read Gemini web quotas for the 5-hour and weekly periods.")).size(12.0).color(crate::settings_theme::color(ui.ctx(),Color32::from_gray(180),Color32::from_gray(75))));
                ui.horizontal_wrapped(|ui|{
                    if ui.button(crate::tr!("打开默认浏览器登录", "Sign in using default browser")).clicked(){self.pending.push(Cmd::OpenUrl("https://gemini.google.com/usage".into()));}
                    if ui.add_enabled(self.quota.gemini_connecting.is_none(),egui::Button::new(crate::tr!("连接已登录的 Chrome", "Connect to Chrome session"))).clicked(){self.quota.note.clear();self.quota.gemini_connecting=Some(quota::gemini::Connect::start(self.quota.alias.clone(),self.quota.gemini_email.clone(),None,self.quota.connect_target.as_ref().and_then(|id|self.quota.config.accounts.iter().find(|a|&a.id==id)).and_then(|a|a.slot.clone())));}
                });
                ui.label(egui::RichText::new(crate::tr!("使用已登录的 Chrome 144+，允许连接后验证额度，无需扩展。", "Sign in using Chrome 144+ and grant access to verify quota.")).size(12.0).color(ui.visuals().weak_text_color()));
                ui.horizontal_wrapped(|ui|{ui.label(crate::tr!("首次在 Chrome 开启原生连接：", "Set up the Chrome connection:"));ui.code("chrome://inspect/#remote-debugging");if ui.small_button(crate::tr!("复制地址", "Copy address")).clicked(){ui.ctx().copy_text("chrome://inspect/#remote-debugging".into());}});
                ui.add(egui::Label::new(egui::RichText::new(crate::tr!("Chrome 会请求浏览器会话访问权限。岛仔仅在连接时读取 Gemini 登录，完成后断开，后续使用本机加密会话刷新。", "Chrome requests permission to read its session. Daozai reads the Gemini sign-in during setup, then disconnects and refreshes from the locally encrypted session.")).size(11.0).color(ui.visuals().weak_text_color())).wrap());
                settings_control_row(ui,crate::tr!("Google 邮箱", "Google email"),80.0,|ui|{ui.add_sized([ui.available_width(),27.0],egui::TextEdit::singleline(&mut self.quota.gemini_email).vertical_align(egui::Align::Center).hint_text(crate::tr!("可选：指定要连接的 Google 邮箱", "Optional: Google email to connect")))});
                ui.collapsing(crate::tr!("高级：手动 Cookie 连接", "Advanced: connect using cookies"),|ui|{
                    ui.label(crate::tr!("在已登录的 Gemini 用量页按 F12，打开「网络」并刷新。选择 gemini.google.com 的用量页文档请求，复制请求头中的 Cookie。", "On the signed-in Gemini usage page, press F12, open Network, and reload. Select the usage page document on gemini.google.com and copy its Cookie request header."));
                    ui.add_sized([ui.available_width(),27.0],egui::TextEdit::singleline(&mut self.quota.gemini_cookie).vertical_align(egui::Align::Center).password(true).hint_text(crate::tr!("粘贴 Cookie 请求头", "Paste Cookie request header")));
                    if ui.add_enabled(self.quota.gemini_connecting.is_none() && !self.quota.gemini_cookie.trim().is_empty()&&!self.quota.gemini_email.trim().is_empty(),egui::Button::new(crate::tr!("验证并连接", "Verify and connect"))).clicked(){self.quota.note.clear();self.quota.gemini_connecting=Some(quota::gemini::Connect::start(self.quota.alias.clone(),self.quota.gemini_email.clone(),Some(std::mem::take(&mut self.quota.gemini_cookie)),self.quota.connect_target.as_ref().and_then(|id|self.quota.config.accounts.iter().find(|a|&a.id==id)).and_then(|a|a.slot.clone())));}
                });
                if self.quota.gemini_connecting.is_some(){ui.horizontal(|ui|{ui.spinner();ui.label(crate::tr!("正在连接并验证 Gemini 额度…", "Connecting to Gemini and verifying quota…"));if ui.button(crate::tr!("取消", "Cancel")).clicked(){self.quota.gemini_connecting=None;self.quota.note=crate::tr!("已取消 Gemini 连接", "Gemini connection canceled").into();}});ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));}
            }else if self.quota.provider==Provider::Doubao{
                ui.label(crate::tr!("查询豆包网页会员的 5 小时、每周及活动额度。", "Read 5-hour, weekly, and event quotas for Doubao web members."));
                let expected=self.quota.connect_target.as_ref().and_then(|id|self.quota.config.accounts.iter().find(|account|&account.id==id)).and_then(|account|account.slot.clone());
                ui.horizontal(|ui|{
                    if ui.add_enabled(self.quota.doubao_connecting.is_none(),egui::Button::new(crate::tr!("浏览器登录", "Sign in with browser"))).clicked(){
                        self.quota.note.clear();self.quota.doubao_connecting=Some(quota::doubao::Connect::start(self.quota.alias.clone(),quota::doubao::LoginSource::Browser,expected.clone()));
                    }
                    if ui.add_enabled(self.quota.doubao_connecting.is_none(),egui::Button::new(crate::tr!("从本机导入", "Import local session"))).clicked(){
                        self.quota.note.clear();self.quota.doubao_connecting=Some(quota::doubao::Connect::start(self.quota.alias.clone(),quota::doubao::LoginSource::Local,expected.clone()));
                    }
                    if ui.button(crate::tr!("打开豆包额度", "Open Doubao quota")).clicked(){self.pending.push(Cmd::OpenUrl("https://www.doubao.com/member/quota-management".into()));}
                });
                ui.add(egui::Label::new(crate::tr!("无需浏览器扩展，在独立窗口完成豆包官网登录。也可导入本机豆包客户端当前账号；登录状态加密保存在本机。", "Sign in to Doubao in a separate window or import the account from its local app. The session is encrypted locally.")).wrap());
                ui.collapsing(crate::tr!("使用 Cookie 连接", "Connect using cookies"),|ui|{
                    ui.label(crate::tr!("在豆包网页按 F12，打开网络，复制额度请求的完整 Cookie 请求头。", "On Doubao, open DevTools with F12. In Network, copy the full Cookie header from the quota request."));
                    ui.add_sized([ui.available_width(),27.0],egui::TextEdit::singleline(&mut self.quota.doubao_cookie).password(true).hint_text(crate::tr!("粘贴 Cookie 请求头", "Paste Cookie request header")));
                    if ui.add_enabled(self.quota.doubao_connecting.is_none()&&!self.quota.doubao_cookie.trim().is_empty(),egui::Button::new(crate::tr!("验证并连接", "Verify and connect"))).clicked(){
                        self.quota.note.clear();self.quota.doubao_connecting=Some(quota::doubao::Connect::start(self.quota.alias.clone(),quota::doubao::LoginSource::Cookie(std::mem::take(&mut self.quota.doubao_cookie)),expected.clone()));
                    }
                });
                if self.quota.doubao_connecting.is_some(){
                    ui.horizontal(|ui|{ui.spinner();ui.label(crate::tr!("正在连接豆包…", "Connecting to Doubao…"));if ui.button(crate::tr!("取消", "Cancel")).clicked(){self.quota.doubao_connecting=None;self.quota.doubao_cookie.clear();self.quota.note=crate::tr!("已取消，未保存豆包登录", "Canceled. The Doubao session was discarded.").into();}});
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                }
            }else if self.quota.provider==Provider::GrokBot{
                ui.horizontal(|ui|{
                    if ui.add_enabled(self.quota.login.is_none(),egui::Button::new(crate::tr!("浏览器登录", "Sign in with browser"))).clicked(){self.quota_login(self.quota.alias.clone());}
                    if ui.button(crate::tr!("从本机导入", "Import local session")).clicked(){self.quota.note=match quota::grok::native_path(){Some(path)=>match self.quota.config.import_grok(&path,&self.quota.alias){Ok(n)=>crate::tr!("新增 {n} 个 Grok Bot 账号", "Added {n} Grok Bot accounts";),Err(e)=>e},None=>crate::tr!("请先安装 Grok Bot 并登录，或使用浏览器连接", "Install Grok Bot and sign in, or connect through your browser").into()};}
                });
                ui.collapsing(crate::tr!("导入其他登录文件", "Import another login file"),|ui|{self.quota_file_form(ui);});
                ui.label(egui::RichText::new(crate::tr!("使用 Grok Bot 对应的账号登录。已有 Grok Build（原 Cursor）账号可继续使用，浏览器授权支持自动续期。", "Sign in with the account you use for Grok Bot. You can use your existing Grok Build (formerly Cursor) account. Browser authorization can renew automatically.")).size(12.0).color(crate::settings_theme::color(ui.ctx(),Color32::from_gray(180),Color32::from_gray(75))));
            }else if self.quota.provider==Provider::Antigravity{
                ui.add(egui::Label::new(crate::tr!("读取当前 Antigravity CLI 登录账号的额度。请先在官方 CLI 中登录。", "Sign in through the official Antigravity CLI to read the current account's quota.")).wrap());
                ui.horizontal_wrapped(|ui|{
                    if ui.button(crate::tr!("连接本机 CLI", "Connect to local CLI")).clicked(){
                        let reconnect=self.quota.connect_target.is_some();
                        let previous=self.quota.config.clone();
                        let result=self.quota.config.connect_antigravity(&self.quota.alias)
                            .and_then(|id|self.quota.config.save_checked().map(|_|id));
                        match result{
                            Ok(id)=>{
                                self.quota.rows.remove(&id);self.quota.stale.remove(&id);self.quota.busy.remove(&id);
                                self.quota.save_snapshots();
                                self.quota.note=if reconnect{crate::tr!("已重新连接 Antigravity", "Antigravity reconnected")}else{crate::tr!("已添加 Antigravity 额度来源", "Antigravity quota source added")}.into();
                                self.pending.push(Cmd::QuotaConnected);open=false;
                            }
                            Err(error)=>{self.quota.config=previous;self.quota.note=error;}
                        }
                    }
                    if ui.button(crate::tr!("安装或更新 CLI", "Install or update CLI")).clicked(){self.pending.push(Cmd::OpenUrl(quota::antigravity::INSTALL_URL.into()));}
                });
            }else if self.quota.provider==Provider::Kiro{
                if ui.add_enabled(self.quota.kiro_connecting.is_none(),egui::Button::new(crate::tr!("连接本机 Kiro", "Connect to local Kiro"))).clicked(){match quota::kiro::path(){Some(path)=>self.quota_start_kiro(path),None=>self.quota.note=crate::tr!("未找到 Kiro 登录目录", "Kiro login folder not found").into()}}
                ui.collapsing(crate::tr!("导入其他登录文件", "Import another login file"),|ui|{self.quota_file_form(ui);});
                ui.label(egui::RichText::new(crate::tr!("只读识别 Kiro 登录缓存，核验用户后显示套餐、有效试用和赠送 / 加购点数；超额上限单独显示。不自动续期，登录过期时请在 Kiro 中重新登录。", "Reads Kiro's local sign-in to verify the account and show plan, trial, bonus, and purchased credits. Overage is shown separately. Sign in again from Kiro if the session expires.")).size(12.0).color(crate::settings_theme::color(ui.ctx(),Color32::from_gray(180),Color32::from_gray(75))));
            }else if self.quota.provider==Provider::Claude{
                ui.add(egui::Label::new(claude_local_notice()).wrap());
                ui.horizontal(|ui|{
                    if ui.button(crate::tr!("读取桌面版本地记录", "Read desktop usage records")).clicked(){self.quota.note=match self.quota.config.connect_claude_desktop(&self.quota.alias){Ok(_)=>{self.pending.push(Cmd::QuotaConnected);crate::tr!("已连接，数据随 Claude 桌面版使用更新", "Connected. Usage updates while you use Claude Desktop.").into()},Err(e)=>e};}
                    if ui.button(crate::tr!("启用 Code 本地采集", "Enable local Code collection")).clicked(){self.quota.note=match self.quota.config.connect_claude_code(&self.quota.alias){Ok(_)=>{self.pending.push(Cmd::QuotaConnected);crate::tr!("本地采集已启用，使用 Claude Code 后更新", "Local collection enabled. Updates as you use Claude Code.").into()},Err(e)=>e};}
                });
                for text in [crate::tr!("桌面版自动从本地用量缓存读取重置时间；缓存不可用时显示未知，额度仍以本地记录为准。", "Claude Desktop reset times come from the local usage cache. Missing reset times appear as unknown."),crate::tr!("Code 本地采集会配置官方状态栏输出，已有状态栏不会被覆盖。仅使用网页版时，暂无可读取的本机记录。", "Local collection configures Claude Code's official status line and preserves existing settings. Web-only usage has no local record.")]{ui.add(egui::Label::new(egui::RichText::new(text).size(12.0).color(ui.visuals().weak_text_color())).wrap());}
                ui.collapsing(crate::tr!("选择本地用量 JSON", "Choose local usage JSON"),|ui|{self.quota_file_form(ui);});
                claude_disclaimer(ui);
            }else{
                self.quota_file_form(ui);
                ui.label(egui::RichText::new(crate::tr!("各账号使用各自的登录文件；移除只取消监控。登录失效时，请在对应工具中重新登录。", "Each account uses its own login file. Removing an account stops monitoring. Sign in again using the original tool when the session expires.")).size(12.0).color(crate::settings_theme::color(ui.ctx(),Color32::from_gray(180),Color32::from_gray(75))));
            }
            if !self.quota.note.is_empty(){
                ui.add_space(8.0);
                let color=crate::settings_theme::color(ui.ctx(),Color32::from_rgb(112,190,255),Color32::from_rgb(24,94,160));
                egui::Frame::new().fill(color.gamma_multiply(0.12)).stroke(egui::Stroke::new(1.0,color.gamma_multiply(0.4))).corner_radius(8).inner_margin(10.0).show(ui,|ui|{
                    ui.set_min_width((ui.available_width()-1.0).max(0.0));
                    ui.label(egui::RichText::new(format!("●  {}",self.quota.note)).size(13.0).strong().color(color));
                });
            }

                if self.quota.login.is_some(){ui.horizontal(|ui|{ui.spinner();ui.label(crate::tr!("等待浏览器登录…", "Waiting for browser sign-in…"));if ui.button(crate::tr!("取消登录", "Cancel sign-in")).clicked(){self.quota.login=None;self.quota.note=crate::tr!("登录已取消", "Sign-in canceled").into();}});ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));}
                if self.quota.gemini_connecting.is_some(){ui.horizontal(|ui|{ui.spinner();ui.label(crate::tr!("正在连接 Gemini…", "Connecting to Gemini…"));});ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));}
                if let Some(connect)=&mut self.quota.kiro_connecting{ui.horizontal(|ui|{ui.spinner();ui.label(if connect.cancelled(){crate::tr!("正在结束 Kiro 查询…", "Canceling Kiro query…")}else{crate::tr!("正在核验 Kiro 用户与额度…", "Verifying Kiro account and quota…")});if !connect.cancelled()&&ui.button(crate::tr!("取消连接", "Cancel connection")).clicked(){connect.cancel();}});ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));}
            });
        });self.quota.connect_open=open;
        if !open{self.quota_close_connection();}
    }
    fn quota_file_form(&mut self,ui:&mut egui::Ui){
        let local=self.quota.provider==Provider::Claude;
        ui.label(if local{crate::tr!("本地用量 JSON 文件", "Local usage JSON")}else{crate::tr!("登录 JSON 文件", "Login JSON")});ui.horizontal(|ui|{ui.add_sized([(ui.available_width()-70.0).max(100.0),28.0],egui::TextEdit::singleline(&mut self.quota.source).vertical_align(egui::Align::Center).hint_text(if local{crate::tr!("选择 Claude 本地用量记录", "Choose a local Claude usage file")}else{crate::tr!("选择该账号的登录文件", "Choose the account's login file")}));if ui.add_sized([62.0,28.0],egui::Button::new(crate::tr!("选择…", "Browse…"))).clicked(){self.pending.push(Cmd::QuotaChooseFile);}});
        if self.quota.provider==Provider::Kiro{
            if ui.add_enabled(self.quota.kiro_connecting.is_none()&&!self.quota.source.trim().is_empty(),egui::Button::new(crate::tr!("验证并连接", "Verify and connect"))).clicked(){self.quota_start_kiro(self.quota.source.trim().into());}
        }else if ui.button(crate::tr!("添加账号", "Add account")).clicked(){match self.quota.config.add(self.quota.provider,self.quota.alias.clone(),self.quota.source.trim().into()){Ok(())=>{self.quota.alias.clear();self.quota.source.clear();self.quota.note=crate::tr!("账号已添加", "Account added").into();},Err(e)=>self.quota.note=e}}
    }
    #[cfg(feature="record")]
    pub fn quota_demo(&mut self,mode:&str){
        use serde_json::json;
        self.quota=State::default();let reset=chrono::Utc::now().timestamp()+8200;
        for(i,(provider,alias))in [(Provider::Codex,"个人"),(Provider::Codex,"工作"),(Provider::Claude,"Claude")].into_iter().enumerate(){let id=format!("demo-{i}");self.quota.config.accounts.push(Account{id:id.clone(),provider,alias:alias.into(),source:format!("demo-{i}.json").into(),slot:None,enabled:true,pinned:mode=="multi" || i==0});let payload=if provider==Provider::Codex{json!({"plan_type":if i==0{"pro"}else{"plus"},"rate_limit":{"primary_window":if mode=="single" && i==0{serde_json::Value::Null}else{json!({"used_percent":28+i*15,"limit_window_seconds":18000,"reset_at":reset})},"secondary_window":{"used_percent":56,"limit_window_seconds":604800,"reset_at":reset+200000}}})}else{json!({"five_hour":{"utilization":45,"resets_at":"2030-01-01T12:00:00Z"},"seven_day":{"utilization":27}})};self.quota.rows.insert(id,quota::parse(provider,&payload));}
        self.quota.config.selected="demo-0".into();self.show_page(6);if self.settings_open{self.settings_tab=11;}
    }
}

/// 常驻胶囊的轮播节拍：先停一会儿额度页，再滑到今日页，来回各一次。
const ROLL_HOLD:f64=7.0;
const ROLL_SLIDE:f64=0.5;
const ROLL_CYCLE:f64=(ROLL_HOLD+ROLL_SLIDE)*2.0;
fn roll_state(t:f64)->(usize,usize,f32){
    let p=t%ROLL_CYCLE;
    if p<ROLL_HOLD{(0,0,0.0)}
    else if p<ROLL_HOLD+ROLL_SLIDE{(0,1,crate::anim::smoothstep(0.0,1.0,((p-ROLL_HOLD)/ROLL_SLIDE) as f32))}
    else if p<ROLL_HOLD*2.0+ROLL_SLIDE{(1,1,1.0)}
    else{(1,0,1.0-crate::anim::smoothstep(0.0,1.0,((p-ROLL_HOLD*2.0-ROLL_SLIDE)/ROLL_SLIDE) as f32))}
}
fn roll_wait(t:f64)->f64{
    let p=t%ROLL_CYCLE;
    let wait=if p<ROLL_HOLD{ROLL_HOLD-p}
        else if p<ROLL_HOLD+ROLL_SLIDE{0.016}
        else if p<ROLL_HOLD*2.0+ROLL_SLIDE{ROLL_HOLD*2.0+ROLL_SLIDE-p}
        else{0.016};
    wait.max(0.016)
}
/// 上下轮播：上一页向上淡出，下一页从下方升入；只有一页时直接画。
fn roll_text(c:&Card,x:f32,baseline:f32,pages:&(Option<String>,Option<String>),roll:(usize,usize,f32),size:f32,weight:W,color:Color32){
    let (from,to,k)=roll;
    let page=|index:usize|if index==0{pages.0.as_deref()}else{pages.1.as_deref()};
    match (page(from),page(to)){
        (None,None)=>{}
        (Some(text),None)|(None,Some(text))=>{c.text(x,baseline,text,size,weight,color,H::Left);}
        (Some(from),Some(to))=>{
            if k<=0.001{c.text(x,baseline,from,size,weight,color,H::Left);}
            else if k>=0.999{c.text(x,baseline,to,size,weight,color,H::Left);}
            else{
                // 先送走上一页再接入下一页，两段文字不在同一位置糊在一起。
                let out=(1.0-k/0.62).clamp(0.0,1.0);let enter=((k-0.38)/0.62).clamp(0.0,1.0);
                if out>0.004{c.faded(out).text(x,baseline-9.0*(1.0-out),from,size,weight,color,H::Left);}
                if enter>0.004{c.faded(enter).text(x,baseline+5.0*(1.0-enter),to,size,weight,color,H::Left);}
            }
        }
    }
}

/// 指针落在哪一天上：按横向位置均分窗口，落在图外返回 None。
fn usage_hover_index(rect:egui::Rect,pointer:Option<egui::Pos2>,count:usize)->Option<usize>{
    let pointer=pointer?;
    if count==0||!rect.contains(pointer){return None;}
    Some((((pointer.x-rect.left())/rect.width()*count as f32).floor() as usize).min(count-1))
}

/// 某一天的具体耗费，悬停时用来替代汇总提示。
fn usage_day_tooltip(summary:&quota::history::Summary,index:usize)->Option<String>{
    let (date,value)=summary.points.get(index)?;
    if index+1==summary.points.len(){
        Some(crate::tr!("今日 {} · {}", "Today {} · {}";date,summary.text(*value)))
    }else{
        Some(format!("{date} · {}",summary.text(*value)))
    }
}

/// 卡片右上角的 30 天迷你走势。返回 false 表示还没有采样，调用方保留原来的表头文字。
fn usage_spark(c:&Card,state:&State,id:&str,x:f32,y:f32,width:f32,height:f32,color:Color32)->bool{
    let Some(summary)=state.usage.summary(id,chrono::Local::now().date_naive())else{return false;};
    let pointer=c.ui.ctx().pointer_hover_pos().map(|p|c.to_local(p));
    let hovered=usage_hover_index(c.rect(x,y-3.0,width,height+6.0),pointer,summary.points.len());
    usage_trend(c,x,y,width,height,&summary.points,color,hovered);
    let tooltip=hovered.and_then(|index|usage_day_tooltip(&summary,index)).unwrap_or_else(||usage_tooltip(&summary));
    c.hit(x-2.0,y-3.0,width+4.0,height+6.0,("quota-usage",&id)).on_hover_text_at_pointer(tooltip);
    true
}

/// 卡片上的走势用连成一片的面积（每个点一根无间隙细柱），小尺寸下比柱状图更容易读。
fn usage_trend(c:&Card,x:f32,y:f32,width:f32,height:f32,points:&[(String,f64)],color:Color32,hovered:Option<usize>){
    if points.is_empty()||width<=1.0{return;}
    let peak=points.iter().map(|(_,value)|*value).fold(0.0f64,f64::max);
    let slot=width/points.len() as f32;
    for (index,(_,value)) in points.iter().enumerate(){
        let today=index+1==points.len();
        let filled=if peak>0.0{((value/peak) as f32*height).max(1.0)}else{1.0};
        let color=if today||hovered==Some(index){color}else{color.gamma_multiply(0.55)};
        c.fill(x+index as f32*slot,y+height-filled,slot+0.6,filled,0.0,color);
    }
}

fn usage_tooltip(summary:&quota::history::Summary)->String{
    let peak=summary.peak().map(|(date,value)|format!("\n{} {} {}",crate::tr!("最高", "Peak"),summary.text(value),date)).unwrap_or_default();
    crate::tr!("今日 {}\n近 7 天 {}\n近 30 天 {}{peak}", "Today {}\nLast 7 days {}\nLast 30 days {}{peak}";
        summary.text(summary.today),summary.text(summary.week),summary.text(summary.month))
}

/// 设置页的「用量统计」：今日 / 近 7 天 / 近 30 天 + 30 天柱状图。
fn usage_stats(ui:&mut egui::Ui,state:&State,account:&Account,color:Color32){
    ui.separator();
    ui.horizontal_wrapped(|ui|{
        ui.label(egui::RichText::new(crate::tr!("用量统计", "Usage")).size(12.0).strong());
        ui.label(egui::RichText::new(crate::tr!("按每天首次采样为基准换算", "Measured from the first sample each day")).size(10.5).color(ui.visuals().weak_text_color()));
    });
    let Some(summary)=state.usage.summary(&account.id,chrono::Local::now().date_naive())else{
        ui.label(egui::RichText::new(crate::tr!("还没有采样数据，刷新几次额度后自动累积", "No samples yet. Numbers build up as quota refreshes.")).size(11.5).color(ui.visuals().weak_text_color()));
        return;
    };
    let cell=((ui.available_width()-16.0)/3.0).max(60.0);
    ui.horizontal(|ui|{
        ui.spacing_mut().item_spacing.x=8.0;
        for (label,value) in [(crate::tr!("今日", "Today"),summary.today),(crate::tr!("近 7 天", "Last 7 days"),summary.week),(crate::tr!("近 30 天", "Last 30 days"),summary.month)]{
            ui.allocate_ui_with_layout(egui::vec2(cell,38.0),egui::Layout::top_down(egui::Align::Min),|ui|{
                ui.set_min_width(cell-8.0);
                ui.label(egui::RichText::new(label).size(10.5).color(ui.visuals().weak_text_color()));
                ui.label(egui::RichText::new(summary.text(value)).size(16.0).strong());
            });
        }
    });
    let width=ui.available_width().max(120.0);
    let (rect,response)=ui.allocate_exact_size(egui::vec2(width,64.0),egui::Sense::hover());
    let hovered=if response.hovered(){usage_hover_index(rect,ui.ctx().pointer_hover_pos(),summary.points.len())}else{None};
    // 柱子落在基线上，基线下方留给日期，避免和说明文字挤在一起。
    let baseline=rect.bottom()-16.0;
    let height=baseline-rect.top()-2.0;
    let track=ui.visuals().weak_text_color().gamma_multiply(0.18);
    let painter=ui.painter();
    painter.rect_filled(egui::Rect::from_min_size(egui::pos2(rect.left(),baseline),egui::vec2(rect.width(),1.0)),0.0,track);
    let slot=rect.width()/summary.points.len() as f32;
    let peak=summary.points.iter().map(|(_,value)|*value).fold(0.0f64,f64::max);
    for (index,(_,value)) in summary.points.iter().enumerate(){
        let today=index+1==summary.points.len();
        let filled=if peak>0.0{((value/peak) as f32*height).max(1.0)}else{1.0};
        let bar=(slot-2.0).max(1.0);
        let bar_color=if today||hovered==Some(index){color}else{color.gamma_multiply(0.5)};
        let x=rect.left()+index as f32*slot;
        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x,baseline-filled),egui::vec2(bar,filled)),1.0,bar_color);
    }
    let weak=ui.visuals().weak_text_color();
    if let Some((date,_))=summary.points.first(){
        painter.text(egui::pos2(rect.left(),baseline+3.0),egui::Align2::LEFT_TOP,date.get(5..).unwrap_or(date),egui::FontId::proportional(9.5),weak);
    }
    painter.text(egui::pos2(rect.right(),baseline+3.0),egui::Align2::RIGHT_TOP,crate::tr!("今天", "Today"),egui::FontId::proportional(9.5),weak);
    let tooltip=hovered.and_then(|index|usage_day_tooltip(&summary,index)).unwrap_or_else(||match summary.peak(){
        Some((date,value))=>crate::tr!("近 30 天每日耗费\n今日 {}\n最高 {} {}", "Daily spend, last 30 days\nToday {}\nPeak {} {}";summary.text(summary.today),summary.text(value),date),
        None=>crate::tr!("近 30 天每日耗费", "Daily spend, last 30 days").into(),
    });
    response.on_hover_text_at_pointer(tooltip);
    ui.label(egui::RichText::new(if summary.unit=="%"{crate::tr!("订阅类按额度使用率折算，不是账单金额", "Subscriptions are measured in quota used, not billed money")}else{crate::tr!("按各服务返回的额度单位累计", "Totals follow the unit each service reports")}).size(10.0).color(ui.visuals().weak_text_color()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_text(shape:&egui::Shape,out:&mut Vec<String>){
        match shape{
            egui::Shape::Text(text)=>out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes)=>for shape in shapes{collect_text(shape,out)},
            _=>{}
        }
    }

    #[test]
    fn snapshots_are_recorded_as_daily_usage_and_survive_restart(){
        let dir=std::env::temp_dir().join(format!("daozai-usage-state-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();let cache=dir.join("ai-quota-cache.json");
        let id="codex-usage".to_string();
        let mut config=Config::default();config.accounts.push(Account{id:id.clone(),provider:Provider::Codex,alias:"测试".into(),source:"fixture.json".into(),slot:None,enabled:true,pinned:true});
        let window=|used:f32|Snapshot{at:chrono::Utc::now().timestamp(),windows:vec![quota::Window{label:"本周".into(),seconds:Some(604800),remaining:100.0-used,reset:None,amount:None}],..Default::default()};
        let mut state=State::restore(config.clone(),cache.clone());
        state.receive(quota::Event{id:id.clone(),result:Ok(window(20.0))});
        state.receive(quota::Event{id:id.clone(),result:Ok(window(35.0))});
        let today=chrono::Local::now().date_naive();
        let summary=state.usage.summary(&id,today).expect("刷新成功后应当有当天用量");
        assert!((summary.today-15.0).abs()<1e-6,"只统计增量，不是已用总量");
        assert!(dir.join("ai-quota-history.json").is_file(),"账本要和快照缓存一起落盘");
        let restored=State::restore(config,cache);
        assert!((restored.usage.summary(&id,today).unwrap().today-15.0).abs()<1e-6,"重启后仍应读回当天用量");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn usage_sections_render_with_and_without_samples(){
        let ctx=egui::Context::default();
        let mut state=State::default();
        let account=Account{id:"acc".into(),provider:Provider::Codex,alias:"测试".into(),source:"fixture.json".into(),slot:None,enabled:true,pinned:true};
        state.config.accounts.push(account.clone());
        let _=ctx.run(egui::RawInput::default(),|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                usage_stats(ui,&state,&account,Color32::from_rgb(142,67,255));
                let c=Card::new(ui,egui::Pos2::ZERO,ui.max_rect());
                assert!(!usage_spark(&c,&state,"acc",300.0,70.0,55.0,9.0,Color32::from_rgb(142,67,255)),"没有采样时不画走势");
            });
        });
        let now=chrono::Local::now();
        let snapshot=|used:f32,minutes:i64|Snapshot{at:now.timestamp()-minutes*60,windows:vec![quota::Window{label:"本周".into(),seconds:Some(604800),remaining:100.0-used,reset:None,amount:None}],..Default::default()};
        state.usage.record(&account,&snapshot(20.0,360),now-chrono::Duration::minutes(360));
        state.usage.record(&account,&snapshot(45.0,180),now-chrono::Duration::minutes(180));
        let accent=Color32::from_rgb(142,67,255);
        let filled=ctx.run(egui::RawInput::default(),|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                usage_stats(ui,&state,&account,accent);
                let c=Card::new(ui,egui::Pos2::ZERO,ui.max_rect());
                assert!(usage_spark(&c,&state,"acc",300.0,70.0,55.0,9.0,accent),"有数据时应画出迷你走势");
            });
        });
        let painted=ctx.tessellate(filled.shapes.clone(),1.0).into_iter().any(|primitive|match primitive.primitive{
            egui::epaint::Primitive::Mesh(mesh)=>mesh.vertices.iter().any(|vertex|vertex.color==accent),
            _=>false,
        });
        assert!(painted,"走势柱应使用账号配色绘制");
        let mut texts=Vec::new();
        for clipped in &filled.shapes{collect_text(&clipped.shape,&mut texts);}
        for label in ["用量统计",crate::tr!("今日", "Today"),crate::tr!("近 7 天", "Last 7 days"),crate::tr!("近 30 天", "Last 30 days")]{
            assert!(texts.iter().any(|text|text==label),"用量统计应显示 {label}：{texts:?}");
        }
    }

    #[test]
    fn usage_chart_hover_maps_to_each_day(){
        let rect=egui::Rect::from_min_size(egui::pos2(10.0,20.0),egui::vec2(300.0,64.0));
        assert_eq!(usage_hover_index(rect,None,30),None,"没有指针时不命中");
        assert_eq!(usage_hover_index(rect,Some(egui::pos2(9.0,30.0)),30),None,"图外不命中");
        assert_eq!(usage_hover_index(rect,Some(egui::pos2(10.0,30.0)),30),Some(0));
        assert_eq!(usage_hover_index(rect,Some(egui::pos2(309.99,30.0)),30),Some(29));
        let summary=quota::history::Summary{key:"b|CNY|¥".into(),unit:"¥".into(),today:3.5,week:10.0,month:20.0,
            points:(0..30).map(|i|(format!("2026-12-{:02}",i+1),if i==29{3.5}else if i==10{2.0}else{0.0})).collect()};
        assert_eq!(usage_day_tooltip(&summary,10).as_deref(),Some("2026-12-11 · ¥2.00"));
        let today=usage_day_tooltip(&summary,29).unwrap();
        assert!(today.contains("2026-12-30")&&today.contains("¥3.50"),"今日提示带日期与金额：{today}");
        assert!(usage_day_tooltip(&summary,30).is_none());
    }

    #[test]
    fn quota_double_ring_gap_stays_constant_when_one_ring_is_full_or_empty() {
        let ctx = egui::Context::default();
        ctx.tessellation_options_mut(|options| options.feathering = false);
        let center = egui::pos2(50.0, 50.0);
        let colors = [Color32::RED, Color32::GREEN];
        for (size, expected) in [(27.0, 1.5), (70.0, 3.0)] {
            for remaining in [[0.0, 50.0], [100.0, 50.0], [50.0, 0.0], [50.0, 100.0]] {
                let output = ctx.run(egui::RawInput::default(), |ctx| {
                    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                        let card = Card::new(ui, egui::Pos2::ZERO, ui.max_rect());
                        quota_rings(&card, center.x, center.y, size, colors, remaining.into_iter());
                    });
                });
                let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
                let bounds = |index: usize| {
                    let color = colors[index];
                    let color = if remaining[index] == 0.0 {
                        crate::paint::mix(color, Color32::BLACK, 0.8)
                    } else {
                        color
                    };
                    primitives.iter().filter_map(|part| match &part.primitive {
                        egui::epaint::Primitive::Mesh(mesh) => Some(&mesh.vertices),
                        _ => None,
                    }).flatten().filter(|vertex| {
                        vertex.color == color && vertex.pos.x > center.x && (vertex.pos.y - center.y).abs() < 0.001
                    }).map(|vertex| vertex.pos.x).fold(
                        (f32::INFINITY, f32::NEG_INFINITY),
                        |(min, max), x| (min.min(x), max.max(x)),
                    )
                };
                let gap = bounds(0).0 - bounds(1).1;
                assert!((gap - expected).abs() < 0.01, "环大小 {size}，剩余 {remaining:?}，间距 {gap}，应为 {expected}");
            }
        }
    }

    #[test]
    fn kiro_pool_details_include_monthly_reset_and_overage_once(){
        let next_reset=(chrono::Utc::now()+chrono::Duration::days(30)).timestamp();
        let s=quota::parse(Provider::Kiro,&serde_json::json!({"userInfo":{"userId":"details-user"},"usageBreakdownList":[{"resourceType":"CREDIT","usageLimitWithPrecision":1000,"currentUsageWithPrecision":1080,"currentOveragesWithPrecision":80,"overageCapWithPrecision":200,"nextDateReset":next_reset}],"overageConfiguration":{"overageStatus":"ENABLED"}})).unwrap();
        let details=snapshot_details(&s);
        assert_eq!(details.matches("月度额度").count(),1);
        assert!(details.contains("超额上限余量：120 / 200 点"));
        assert!(details.contains("重置"));
    }
    #[test] fn api_details_include_third_window_tools_and_resets(){
        let w=|label:&str|quota::Window{label:label.into(),seconds:None,remaining:0.0,reset:Some(4102444800),amount:None};
        let snapshot=Snapshot{windows:vec![w("滚动"),w("本周"),w("本月")],extra:vec![w("工具额度")],..Default::default()};
        let detail=snapshot_details(&snapshot);for label in ["滚动","本周","本月","工具额度"]{assert!(detail.contains(label));}assert!(detail.contains("重置"));
    }
    #[test]
    fn claude_local_quota_displays_only_recorded_reset_times(){
        let now=chrono::Local::now();let id="local-fixture".to_string();
        let account=Account{id:id.clone(),provider:Provider::Claude,alias:"离线账号".into(),source:"fixture/config.json".into(),slot:Some("fixture-slot".into()),enabled:true,pinned:true};
        let mut state=State::default();state.config.accounts.push(account.clone());
        let window=quota::Window{label:"5 小时".into(),seconds:Some(18000),remaining:37.5,reset:None,amount:None};
        let snapshot=Snapshot{at:now.timestamp(),windows:vec![window.clone()],..Default::default()};
        state.receive(quota::Event{id:id.clone(),result:Ok(snapshot.clone())});
        assert_eq!(reset_text(window.reset,&now),"重置时间未知");
        assert_eq!(state.rows[&id].as_ref().unwrap().windows[0],window);
        let later=now+chrono::Duration::minutes(11);
        assert_eq!(reset_text(window.reset,&later),"重置时间未知");
        assert_eq!(state.rows[&id].as_ref().unwrap().windows[0].remaining,37.5,"缺少重置时间不能影响额度百分比");
        let actual=quota::Window{reset:Some(now.timestamp()+1200),remaining:20.0,..window.clone()};
        assert_ne!(reset_text(actual.reset,&now),"重置时间未知");
        state.receive(quota::Event{id:id.clone(),result:Ok(Snapshot{windows:vec![actual.clone()],..snapshot})});
        assert_eq!(state.rows[&id].as_ref().unwrap().windows[0],actual,"本地更新仍应正常生效");
    }
    #[test]
    fn claude_local_records_do_not_restore_old_online_snapshots_or_claim_a_new_update(){
        let path=std::env::temp_dir().join(format!("daozai-claude-cache-{}.json",std::process::id()));
        let mut config=Config::default();let id="claude-local".to_string();config.accounts.push(Account{id:id.clone(),provider:Provider::Claude,alias:"Claude".into(),source:"desktop/config.json".into(),slot:Some("fixture".into()),enabled:true,pinned:true});
        let at=chrono::Utc::now().timestamp()-3600;let snapshot=Snapshot{at,windows:vec![quota::Window{label:"5 小时".into(),seconds:Some(18000),remaining:72.0,reset:None,amount:None}],..Default::default()};
        std::fs::write(&path,serde_json::json!({&id:{"provider":"Claude","slot":"fixture","snapshot":snapshot}}).to_string()).unwrap();
        let mut state=State::restore(config.clone(),path.clone());assert!(state.rows.is_empty(),"迁移后不能把旧联网缓存显示为本地数据");
        state.receive(quota::Event{id:id.clone(),result:Ok(snapshot)});assert!(state.stale[&id].contains("本地记录较旧"));
        let restored=State::restore(config,path.clone());assert_eq!(restored.rows[&id].as_ref().unwrap().at,at,"读取缓存不能刷新官方记录时间");std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn claude_verified_history_survives_client_exit_and_island_restart(){
        let path=std::env::temp_dir().join(format!("daozai-claude-exit-{}.json",std::process::id()));let mut config=Config::default();let id="claude-closed".to_string();config.accounts.push(Account{id:id.clone(),provider:Provider::Claude,alias:"Claude".into(),source:"desktop/config.json".into(),slot:Some("verified-owner".into()),enabled:true,pinned:true});
        let at=chrono::Utc::now().timestamp()-60;let snapshot=Snapshot{at,windows:vec![quota::Window{label:"本周".into(),seconds:Some(604800),remaining:16.0,reset:Some(at+86400),amount:None}],..Default::default()};
        let mut state=State::restore(config.clone(),path.clone());state.receive(quota::Event{id:id.clone(),result:Ok(snapshot.clone())});state.receive(quota::Event{id:id.clone(),result:Err("客户端已关闭，等待新记录".into())});assert_eq!(state.rows[&id].as_ref().unwrap().windows,snapshot.windows);assert!(state.stale.contains_key(&id));
        let mut restarted=State::restore(config,path.clone());assert_eq!(restarted.rows[&id].as_ref().unwrap().windows,snapshot.windows);restarted.receive(quota::Event{id:id.clone(),result:Err("等待新记录".into())});assert_eq!(restarted.rows[&id].as_ref().unwrap().windows,snapshot.windows);assert_eq!(restarted.rows[&id].as_ref().unwrap().at,at);std::fs::remove_file(path).unwrap();
    }
    #[test] fn side_amounts_stay_short(){
        for (value,symbol,expected) in [(4.18,"¥","¥4.1"),(999.9,"¥","¥999"),(9999.0,"¥","¥9.99k"),(28560.0,"","2.85万"),(123456.7,"¥","¥12.3万"),
            (1234567.8,"¥","¥123万"),(99999999.0,"¥","¥0.99亿"),(12345678901.0,"","123亿"),(-12.5,"¥","-¥12.5"),(0.0,"","0"),(0.04,"¥","¥0")] {
            assert_eq!(side_amount(value,symbol),expected,"{value}");
        }
        assert!(side_amount(f64::NAN,"¥").contains("--"));
    }
    #[test] fn deepseek_missing_balance_distinguishes_loading_and_failure(){
        let mut state=State::default();assert!(state.balance_loading("test"));assert!(state.balance_text("test").is_none());
        state.rows.insert("test".into(),Err("无法连接".into()));assert!(!state.balance_loading("test"));assert!(state.balance_text("test").is_none());
        state.busy.insert("test".into());assert!(state.balance_loading("test"));
    }
    #[test] fn zcode_badge_has_clear_corners_and_a_visible_edge(){
        let icon=egui_extras::image::load_svg_bytes_with_size(include_bytes!("../assets/ai-icons/zcode.svg"),Some(egui::load::SizeHint::Size(26,26))).unwrap();
        for (x,y) in [(3,3),(22,3),(3,22),(22,22)] {assert_eq!(icon[(x,y)].a(),0);}
        assert!(icon[(13,1)].a()>180);
        assert!(icon.pixels.iter().filter(|p|p.r()>230&&p.a()>240).count()>35);
    }
    #[test] fn relay_key_icons_remain_visible_in_light_skins(){
        let ctx=egui::Context::default();
        for provider in [Provider::NewApi,Provider::OneApi,Provider::Sub2Api]{
            let texture=logo_texture(&ctx,provider,24).unwrap();
            for palette in [crate::skin_paint::CREAM,crate::skin_paint::GLASS_LIGHT]{
                let mut mesh=egui::Mesh::with_texture(texture.id());
                mesh.add_rect_with_uv(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(24.0,24.0)),egui::Rect::from_min_max(egui::Pos2::ZERO,egui::pos2(1.0,1.0)),Color32::WHITE);
                let mut shape=egui::Shape::mesh(mesh);crate::skin_paint::recolor(&mut shape,&palette);
                if let egui::Shape::Mesh(mesh)=shape{assert!(mesh.vertices.iter().all(|v|v.color.r()<80),"浅色皮肤上的钥匙应跟随文字变深");}else{panic!("应绘制钥匙纹理");}
            }
        }
    }
    #[test] fn deepseek_badge_keeps_brand_blue_in_every_skin(){
        use crate::model::Skin;
        for skin in [Skin::Classic,Skin::Cream,Skin::GlassLight,Skin::GlassDark]{
            let image=egui_extras::image::load_svg_bytes_with_size(deepseek_badge_svg(skin).as_bytes(),Some(egui::load::SizeHint::Size(100,100))).unwrap();
            assert!(image.pixels.iter().any(|p|*p==Color32::from_rgb(77,107,254)));
            let id=egui::TextureId::User(0xDEE5);crate::skin_paint::mark_monochrome(id);crate::skin_paint::mark_colored(id);
            let mut mesh=egui::Mesh::with_texture(id);mesh.add_rect_with_uv(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(24.0,24.0)),egui::Rect::from_min_max(egui::Pos2::ZERO,egui::pos2(1.0,1.0)),Color32::WHITE);
            let mut shape=egui::Shape::mesh(mesh);crate::skin_paint::recolor(&mut shape,&crate::skin_paint::CREAM);
            if let egui::Shape::Mesh(mesh)=shape{assert!(mesh.vertices.iter().all(|v|v.color==Color32::WHITE));}else{panic!("徽标应保留纹理");}
        }
    }
    #[test]
    #[ignore="只读验证本机已启用账号冷启动时可恢复额度"]
    fn quota_live_cold_start(){
        let state=State::restore(Config::load(),crate::model::config_dir().join("ai-quota-cache.json"));
        let enabled:Vec<_>=state.config.accounts.iter().filter(|a|a.enabled).collect();
        assert!(!enabled.is_empty());
        for a in enabled {
            assert!(matches!(state.rows.get(&a.id),Some(Ok(_))),"{} 缺少上次记录",a.provider.name());
            assert!(state.stale.contains_key(&a.id));
            println!("{} 已从磁盘恢复",a.provider.name());
        }
    }
    #[test] fn restart_restores_last_balance_only_for_the_bound_account(){
        let path=std::env::temp_dir().join(format!("daozai-quota-restart-{}.json",std::process::id()));
        let mut config=Config::default();
        let id=config.connect_workbuddy("fixture".into(),"测试账号".into());
        let mut state=State::restore(config.clone(),path.clone());
        let snapshot=quota::workbuddy::parse(&serde_json::json!({"code":0,"data":{"Packages":[{"CycleRemainCapacity":2000}]}})).unwrap();
        state.receive(quota::Event{id:id.clone(),result:Ok(snapshot)});
        let mut restored=State::restore(config.clone(),path.clone());
        assert_eq!(restored.balance_text(&id).as_deref(),Some("2k"));
        assert!(restored.stale.contains_key(&id));
        restored.receive(quota::Event{id:id.clone(),result:Err("浏览器未启动".into())});
        assert_eq!(restored.balance_text(&id).as_deref(),Some("2k"));
        config.accounts[0].slot=Some("不同账号".into());
        assert!(State::restore(config,path.clone()).rows.is_empty());
        std::fs::remove_file(path).unwrap();
    }
    #[test] fn deepseek_refresh_failure_keeps_balance_until_success(){
        let mut state=State::default();let id=state.config.connect_deepseek("test".into(),"DeepSeek".into());
        let snapshot=quota::deepseek::parse(&serde_json::json!({"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":"12800.00","granted_balance":"800","topped_up_balance":"12000"}]})).unwrap();
        state.receive(quota::Event{id:id.clone(),result:Ok(snapshot.clone())});state.receive(quota::Event{id:id.clone(),result:Err("连接失败".into())});
        assert_eq!(state.rows[&id].as_ref().unwrap().wallet.as_ref().unwrap().primary().total,12800.0);assert!(state.stale.contains_key(&id));
        state.receive(quota::Event{id:id.clone(),result:Ok(snapshot)});assert!(!state.stale.contains_key(&id));
    }

    use chrono::TimeZone;
    #[test]
    fn quota_logo_matches_screen_pixels_at_each_display_scale(){
        for scale in [1.0,1.25,1.5,1.75,2.0] {
            let ctx=egui::Context::default();egui_extras::install_image_loaders(&ctx);
            for provider in Provider::ALL {for size in [10.0,12.0,20.0,24.0] {
                let raw=egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(120.0,80.0))),viewports:std::iter::once((egui::ViewportId::ROOT,egui::ViewportInfo{native_pixels_per_point:Some(scale),..Default::default()})).collect(),..Default::default()};
                let output=ctx.run(raw,|ctx|{egui::CentralPanel::default().frame(egui::Frame::new()).show(ctx,|ui|{
                    let c=Card::new(ui,egui::pos2(0.37,0.21),ui.max_rect());logo(&c,provider,32.25,32.5,size);
                });});
                let mesh=output.shapes.iter().find_map(|s|match &s.shape{egui::Shape::Mesh(mesh)=>Some(mesh),_=>None}).expect("应绘制厂商图标");
                let image=&output.textures_delta.set.iter().find(|(id,_)|*id==mesh.texture_id).expect("不同尺寸应各自生成纹理").1.image;
                let pixels=(size*scale).round() as usize;
                assert_eq!(image.size(),[pixels,pixels],"图标应按屏幕像素生成，厂商={}，缩放={scale}",provider.name());
                for v in &mesh.vertices {
                    assert!((v.pos.x*scale-(v.pos.x*scale).round()).abs()<0.001 && (v.pos.y*scale-(v.pos.y*scale).round()).abs()<0.001,"图标边界应对齐物理像素");
                }
                if let egui::ImageData::Color(image)=image {
                    if provider==Provider::Doubao{
                        assert!(image.pixels.iter().any(|pixel|pixel.a()>150&&pixel.b()>pixel.r().saturating_add(20)),"豆包头像应保留官方原始配色");
                        assert!(image.pixels.iter().any(|pixel|pixel.a()==0),"豆包头像应保留透明底");
                    }else if provider==Provider::MiniMax{
                        let original=egui_extras::image::load_svg_bytes_with_size(include_bytes!("../assets/ai-icons/minimax.svg"),Some(egui::load::SizeHint::Size(pixels as u32,pixels as u32))).unwrap();
                        assert_eq!(image.pixels,original.pixels,"MiniMax 应保留品牌颜色和透明边缘");
                    }else{for pixel in &image.pixels {let expected=if keeps_brand_color(provider){*pixel}else if provider==Provider::DeepSeek{Color32::from_rgba_unmultiplied(77,107,254,pixel.a())}else{Color32::from_white_alpha(pixel.a())};assert_eq!(*pixel,expected,"标识颜色与透明边缘应保持一致");}}
                }
            }}
        }
    }
    #[test]
    fn antigravity_quota_details_keep_inactive_windows_and_ai_credits(){
        let window=|label:&str,remaining:f32,seconds:i64|quota::Window{
            label:label.into(),seconds:Some(seconds),remaining,reset:None,amount:None,
        };
        let snapshot=Snapshot{
            windows:vec![window("Gemini · 5 小时",76.0,18000),window("Gemini · 每周",0.1,604800)],
            extra:vec![window("Argon · 每周",0.0,604800)],
            antigravity:Some(quota::antigravity::Details{
                credits:Some(12.5),
                unavailable:vec![
                    quota::antigravity::UnavailableWindow{label:"Claude / GPT · 5 小时".into(),reset:None,disabled:true},
                    quota::antigravity::UnavailableWindow{label:"Claude / GPT · 每周".into(),reset:None,disabled:false},
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(snapshot.rings().iter().map(|row|row.label.as_str()).collect::<Vec<_>>(),["Argon · 每周","Gemini · 每周"]);
        let details=snapshot_details(&snapshot);
        for row in ["Gemini · 5 小时：剩余 76%","Gemini · 每周：剩余 <1%","Argon · 每周：剩余 0%",
            "Claude / GPT · 5 小时：已停用","Claude / GPT · 每周：不可用","AI 积分：12.5","重置时间未知"]{
            assert!(details.contains(row),"缺少额度明细：{row}");
        }
        let status=Snapshot{antigravity:Some(quota::antigravity::Details{
            mode:Some(quota::antigravity::Mode::Enterprise),..Default::default()
        }),..Default::default()};
        assert_eq!(quota_summary(&status),"企业共享额度");
        assert!(status.rings().is_empty());
    }

    #[test]
    fn quota_reset_uses_local_calendar_dates_and_clock_times(){
        let now=chrono::Local.with_ymd_and_hms(2026,10,31,22,0,0).unwrap();
        for (parts,expected) in [
            ((2026,10,31,23,30),"今天 23:30 重置"),
            ((2026,11,1,9,0),"11月1日 09:00 重置"),
            ((2026,11,3,9,0),"11月3日 09:00 重置"),
            ((2027,1,1,9,0),"2027/1/1 09:00 重置"),
        ] {
            let (year,month,day,hour,minute)=parts;
            let at=chrono::Local.with_ymd_and_hms(year,month,day,hour,minute,0).unwrap().timestamp();
            assert_eq!(reset_text(Some(at),&now),expected);
        }
    }
    #[test]
    fn quota_reset_does_not_invent_missing_or_expired_times(){
        let now=chrono::Local.with_ymd_and_hms(2026,10,31,22,0,0).unwrap();
        assert_eq!(reset_text(None,&now),"重置时间未知");
        assert_eq!(reset_text(Some(i64::MAX),&now),"重置时间未知");
        assert_eq!(reset_text(Some(now.timestamp()),&now),"等待刷新");
        assert_eq!(reset_text(Some(now.timestamp()-1),&now),"等待刷新");
    }
}

// ---------------------------------------------------------------- 左右停靠：竖向额度
// 侧边停靠时额度竖排在胶囊里：环形额度一个圆环一行；余额类（DeepSeek、WorkBuddy）图标在上、金额在下。
pub(crate) const SIDE_QUOTA_RING_H:f32=30.0;

/// 侧边竖排的金额：4.1、999、9.99k、99.9万、999万、0.12亿……截断不进位，避免显示得比实际多。
pub(crate) fn side_amount(value:f64,symbol:&str)->String{
    if !value.is_finite(){return format!("{symbol}--");}
    let n=value.abs();
    let (mut v,mut unit)=if n>=100_000_000.0{(n/100_000_000.0,"亿")}else if n>=10_000.0{(n/10_000.0,"万")}else if n>=1000.0{(n/1000.0,"k")}else{(n,"")};
    if unit=="万" && v>=1000.0 {v=n/100_000_000.0;unit="亿";}
    let digits=if unit.is_empty(){if v<100.0{1}else{0}}else if v<10.0{2}else if v<100.0{1}else{0};
    let factor=10f64.powi(digits);
    let text=format!("{:.*}",digits as usize,(v*factor).trunc()/factor);
    let text=if text.contains('.'){text.trim_end_matches('0').trim_end_matches('.').to_string()}else{text};
    format!("{}{symbol}{text}{unit}",if value<0.0 && text!="0"{"-"}else{""})
}
pub(crate) const SIDE_QUOTA_BALANCE_H:f32=38.0;
impl App {
    pub(crate) fn quota_side_items(&self)->Vec<(usize,f32)>{
        self.quota_bar_indices().into_iter().map(|i|{
            let balance=self.quota.config.accounts[i].provider.balance();
            (i,if balance{SIDE_QUOTA_BALANCE_H}else{SIDE_QUOTA_RING_H})
        }).collect()
    }

    pub(crate) fn draw_quota_side(&mut self,c:&Card,cx:f32,mid:f32,height:f32,i:usize){
        let Some(a)=self.quota.config.accounts.get(i).cloned() else{return};
        let snapshot=self.quota.rows.get(&a.id).and_then(|r|r.as_ref().ok()).cloned();
        let summary;
        if a.provider.balance(){
            let icon_y=mid-7.0;
            if a.provider!=Provider::DeepSeek{account_logo(c,a.provider,self.quota.config.relay_icon(&a),cx,icon_y,20.0);}else{deepseek_badge(c,self.quota_badge_skin(),cx,icon_y,22.0);}
            let loading=self.quota.balance_loading(&a.id);let stale=self.quota.stale.contains_key(&a.id);
            if stale||(!loading&&snapshot.is_none()){
                c.circle(cx+8.0,icon_y+8.0,3.6,Color32::BLACK);
                c.circle(cx+8.0,icon_y+8.0,2.4,Color32::from_rgb(240,165,84));
            }
            if let Some(text)=self.quota.balance_text(&a.id){
                let wallet=snapshot.as_ref().and_then(|s|s.wallet.as_ref());
                let color=if stale{theme::GRAY}else if wallet.is_some_and(|w|!w.available||w.primary().total<=0.0){Color32::from_rgb(255,166,77)}else{theme::WHITE};
                // 竖向胶囊只有 34 点宽：用更短的写法（最多约 4 位有效字符），放不下再缩小字号。
                let short=snapshot.as_ref().and_then(|s|s.wallet.as_ref().map(|w|side_amount(w.primary().total,w.primary().symbol()))
                    .or_else(||s.credits.as_ref().map(|c|side_amount(c.remaining,""))).or_else(||s.relay.as_ref().map(|q|q.compact().split(" · ").next().unwrap_or(crate::tr!("未知", "Unknown")).to_owned()))).unwrap_or_else(||text.clone());
                let size=[9.5,8.5,7.5].into_iter().find(|&size|c.text_w(&short,size,W::Bold)<=34.0).unwrap_or(7.5);
                let shown=c.fit(&short,size,W::Bold,34.0);
                c.text(cx,mid+15.0,&shown,size,W::Bold,color,H::Center);
                summary=format!("{} {text}",if a.provider.relay(){crate::tr!("额度", "Quota")}else{crate::tr!("余额", "Balance")});
            }else if loading{
                let active=(self.t*3.0) as usize%3;
                for dot in 0..3{c.circle(cx-5.0+dot as f32*5.0,mid+11.0,1.5,theme::GRAY.gamma_multiply(if dot==active{1.0}else{0.35}));}
                c.ui.ctx().request_repaint_after(std::time::Duration::from_millis(160));
                summary=crate::tr!("正在更新", "Updating").into();
            }else{summary=crate::tr!("余额暂不可用", "Balance unavailable").into();}
        }else{
            ring(c,&a,snapshot.as_ref(),cx,mid,26.0,accent_colors(&self.quota.config,&a));
            let mut same=self.quota.config.accounts.iter().filter(|other|other.provider==a.provider && other.enabled);
            if same.clone().count()>1{let n=same.position(|other|other.id==a.id).unwrap_or(0)+1;c.circle(cx+10.0,mid+9.0,4.5,Color32::from_gray(225));c.text(cx+10.0,mid+11.8,&n.to_string(),6.5,W::Bold,Color32::BLACK,H::Center);}
            summary=self.quota_ring_summary(&a,snapshot.as_ref());
        }
        let hit=c.hit(cx-17.0,mid-height/2.0,34.0,height,("quota-side",&a.id));
        if bar_tooltip(hit,format!("{} · {}\n{}",a.provider.display_name(),a.alias,summary)).clicked(){
            #[cfg(feature = "sdk-js")]
            {self.quota.selected_plugin=None;}
            self.quota.config.selected=a.id.clone();self.quota.config.save();self.show_page(6);
        }
    }
}
/// 设置页账号折叠行上的一句额度摘要。
fn quota_summary(s:&crate::quota::Snapshot)->String{
    if s.antigravity.is_some(){
        return s.antigravity_windows().first().map(|w|w.summary()).unwrap_or_else(||antigravity_status(s).into());
    }
    if let Some(credits)=&s.credits{return crate::tr!("积分 {}", "Credits {}";credits.full());}
    if let Some(wallet)=&s.wallet{return if wallet.available{crate::tr!("余额 {}", "Balance {}";wallet.primary().full(wallet.primary().total))}else{crate::tr!("余额不可用", "Balance unavailable").into()};}
    if let Some(window)=s.rings().first(){return crate::tr!("{} 剩余 {}", "{} · {} left";window.display_label(),window.value_text());}
    crate::tr!("已连接", "Connected").into()
}
