//! Agent 额度。配置只保存登录引用，独立授权由系统安全保存。
use serde_json::{json, Value};
use std::{borrow::Cow, collections::HashMap, fs, io::Read, path::{Path, PathBuf}, sync::mpsc, time::{Duration, Instant}};
use base64::Engine;
#[path="grok_quota.rs"]
pub(crate) mod grok;
#[path="gemini_quota.rs"]
pub(crate) mod gemini;
#[path="doubao_quota.rs"]
pub(crate) mod doubao;
#[path="claude_quota.rs"]
mod claude;
#[path="quota_history.rs"]
pub(crate) mod history;
#[path="workbuddy_quota.rs"]
pub(crate) mod workbuddy;
#[path="deepseek_quota.rs"]
pub(crate) mod deepseek;
#[path="plan_quota.rs"]
pub(crate) mod plans;
#[path="relay_quota.rs"]
pub(crate) mod relay;
#[path="api_quota.rs"]
pub(crate) mod api;
#[path="kiro_quota.rs"]
pub(crate) mod kiro;
#[path="antigravity_quota/mod.rs"]
pub(crate) mod antigravity;
#[path="native_auth.rs"]
mod native_auth;

pub struct Discovery {pub added:usize,pub notes:Vec<String>}
pub(crate) const ZCODE_RECONNECT:&str="请用 GLM Coding Plan 套餐 Key 重新连接。ZCode 体验额度可在官方客户端查看。";
impl Discovery {
    pub fn message(&self)->String{
        let mut text=if self.added>0{crate::tr!("新增 {} 个账号", "Added {} accounts";self.added)}else{crate::tr!("未发现新的本机账号", "No new local accounts found").into()};
        if !self.notes.is_empty(){text.push_str("；");text.push_str(&self.notes.join("；"));}text
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Provider { #[default] Codex, Claude, Kimi, GrokBot, Gemini, ZCode, WorkBuddy, DeepSeek, OpenCodeGo, MiniMax, Glm, NewApi, OneApi, Sub2Api, Kiro, Doubao, RelayGeneral, RelayCustom, Antigravity }
impl Provider {
    pub const ALL: [Self; 19] = [Self::Codex, Self::Claude, Self::Kimi, Self::GrokBot, Self::Gemini, Self::ZCode, Self::WorkBuddy, Self::DeepSeek, Self::OpenCodeGo, Self::MiniMax, Self::Glm, Self::NewApi, Self::OneApi, Self::Sub2Api, Self::Kiro, Self::Doubao, Self::RelayGeneral, Self::RelayCustom, Self::Antigravity];
    pub fn name(self) -> &'static str { match self {Self::Codex=>"Codex",Self::Claude=>"Claude",Self::Kimi=>"Kimi",Self::GrokBot=>"Grok Bot",Self::Gemini=>"Gemini",Self::ZCode=>"ZCode",Self::WorkBuddy=>"WorkBuddy",Self::DeepSeek=>"DeepSeek",Self::OpenCodeGo=>"OpenCode Go",Self::MiniMax=>"MiniMax",Self::Glm=>"GLM",Self::NewApi=>"New API",Self::OneApi=>"One API",Self::Sub2Api=>"Sub2API",Self::Kiro=>"Kiro",Self::Doubao=>"豆包",Self::RelayGeneral=>"通用余额",Self::RelayCustom=>"自定义查询",Self::Antigravity=>"Antigravity"} }
    pub(crate) fn display_name(self) -> &'static str {
        match self {
            Self::Doubao => crate::tr!("豆包", "Doubao"),
            Self::RelayGeneral => crate::tr!("通用余额", "General balance"),
            Self::RelayCustom => crate::tr!("自定义查询", "Custom query"),
            _ => self.name(),
        }
    }
    pub fn api_key(self)->bool{matches!(self,Self::OpenCodeGo|Self::MiniMax|Self::Glm)||self.relay()}
    pub fn relay(self)->bool{matches!(self,Self::NewApi|Self::OneApi|Self::Sub2Api|Self::RelayGeneral|Self::RelayCustom)}
    pub fn balance(self)->bool{matches!(self,Self::WorkBuddy|Self::DeepSeek)||self.relay()}
    fn parse(s: &str) -> Option<Self> {if s.eq_ignore_ascii_case("grokbot"){return Some(Self::GrokBot);}if s.eq_ignore_ascii_case("doubao"){return Some(Self::Doubao);}Self::ALL.into_iter().find(|p|p.name().eq_ignore_ascii_case(s))}
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accent { #[default] Brand, Violet, Orange, Blue, Cyan, Pink, Gold, Green }
impl Accent {
    pub const ALL:[Self;8]=[Self::Brand,Self::Violet,Self::Orange,Self::Blue,Self::Cyan,Self::Pink,Self::Gold,Self::Green];
    pub fn key(self)->&'static str{match self{Self::Brand=>"brand",Self::Violet=>"violet",Self::Orange=>"orange",Self::Blue=>"blue",Self::Cyan=>"cyan",Self::Pink=>"pink",Self::Gold=>"gold",Self::Green=>"green"}}
    pub fn label(self)->&'static str{match self{Self::Brand=>crate::tr!("跟随厂商", "Service color"),Self::Violet=>crate::tr!("蓝紫", "Violet"),Self::Orange=>crate::tr!("暖橙", "Orange"),Self::Blue=>crate::tr!("湛蓝", "Blue"),Self::Cyan=>crate::tr!("青蓝", "Cyan"),Self::Pink=>crate::tr!("玫红", "Pink"),Self::Gold=>crate::tr!("金黄", "Gold"),Self::Green=>crate::tr!("翠绿", "Green")}}
    fn parse(key:&str)->Self{Self::ALL.into_iter().find(|c|c.key()==key).unwrap_or_default()}
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {pub id:String, pub provider:Provider, pub alias:String, pub source:PathBuf, pub slot:Option<String>, pub enabled:bool, pub pinned:bool}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RelayIcon {
    #[default]
    Key,
    Layers,
    Plane,
    Bolt,
    Link,
    Arrows,
    Box,
    Blossom,
}
impl RelayIcon {
    pub(crate) const ALL: [Self; 8] = [
        Self::Key, Self::Layers, Self::Plane, Self::Bolt, Self::Link, Self::Arrows, Self::Box, Self::Blossom,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Layers => "layers",
            Self::Plane => "plane",
            Self::Bolt => "bolt",
            Self::Link => "link",
            Self::Arrows => "arrows",
            Self::Box => "box",
            Self::Blossom => "blossom",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Key => crate::tr!("默认钥匙", "Default key"),
            Self::Layers => crate::tr!("叠层", "Layers"),
            Self::Plane => crate::tr!("纸飞机", "Paper plane"),
            Self::Bolt => crate::tr!("闪电", "Lightning"),
            Self::Link => crate::tr!("连接", "Link"),
            Self::Arrows => crate::tr!("双向箭头", "Two arrows"),
            Self::Box => crate::tr!("方盒", "Box"),
            Self::Blossom => crate::tr!("樱花", "Cherry blossom"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {pub enabled:bool, pub compact:bool, pub selected:String, pub accounts:Vec<Account>, pub colors:HashMap<String,Accent>, pub(crate) relay_icons:HashMap<String,RelayIcon>}
impl Default for Config {fn default()->Self {Self{enabled:true,compact:true,selected:String::new(),accounts:vec![],colors:HashMap::new(),relay_icons:HashMap::new()}}}
impl Config {
    pub fn load()->Self {
        let path=crate::model::config_dir().join("ai-quota.json");
        let Ok(raw)=fs::read(&path) else {return Self::default();};
        serde_json::from_slice(&raw).ok().map(|v|Self::from_json(&v)).unwrap_or_default()
    }
    fn from_json(v:&Value)->Self {
        let accounts:Vec<_>=v["accounts"].as_array().into_iter().flatten().filter_map(|a|Some(Account{
            id:a["id"].as_str()?.into(),provider:Provider::parse(a["provider"].as_str()?)?,alias:a["alias"].as_str()?.into(),source:PathBuf::from(a["source"].as_str()?),slot:a["slot"].as_str().map(str::to_owned),enabled:a["enabled"].as_bool().unwrap_or(true),pinned:a["pinned"].as_bool().unwrap_or(false)
        })).collect();
        let colors=v["colors"].as_object().into_iter().flatten().filter_map(|(id,value)|{let color=Accent::parse(value.as_str()?);(color!=Accent::Brand).then(||(id.clone(),color))}).collect();
        let relay_icons=accounts.iter().filter(|a|a.provider.relay()).filter_map(|a|{
            let key=v["relay_icons"][a.id.as_str()].as_str()?;
            let icon=RelayIcon::ALL.into_iter().find(|icon|icon.key()==key && *icon!=RelayIcon::Key)?;
            Some((a.id.clone(),icon))
        }).collect();
        Self{enabled:v["enabled"].as_bool().unwrap_or(true),compact:v["compact"].as_bool().unwrap_or(true),selected:v["selected"].as_str().unwrap_or_default().into(),accounts,colors,relay_icons}
    }
    fn json(&self)->Value {
        let colors:serde_json::Map<String,Value>=self.colors.iter().map(|(id,color)|(id.clone(),json!(color.key()))).collect();
        let relay_icons:serde_json::Map<String,Value>=self.relay_icons.iter().map(|(id,icon)|(id.clone(),json!(icon.key()))).collect();
        json!({"enabled":self.enabled,"compact":self.compact,"selected":self.selected,"colors":colors,"relay_icons":relay_icons,"accounts":self.accounts.iter().map(|a|json!({"id":a.id,"provider":a.provider.name(),"alias":a.alias,"source":a.source,"slot":a.slot,"enabled":a.enabled,"pinned":a.pinned})).collect::<Vec<_>>()})
    }
    pub(crate) fn relay_icon(&self, account:&Account)->RelayIcon {
        if account.provider.relay() {self.relay_icons.get(&account.id).copied().unwrap_or_default()}
        else {RelayIcon::Key}
    }
    pub(crate) fn set_relay_icon(&mut self, account:&Account, icon:RelayIcon) {
        if !account.provider.relay() {return;}
        if icon==RelayIcon::Key {self.relay_icons.remove(&account.id);}
        else {self.relay_icons.insert(account.id.clone(),icon);}
    }
    pub fn save(&self) {let _=self.save_checked();}
    pub(crate) fn save_checked(&self)->Result<(),String>{
        let dir=crate::model::config_dir();fs::create_dir_all(&dir).map_err(|_|"无法创建额度配置目录")?;
        let raw=serde_json::to_vec_pretty(&self.json()).map_err(|_|"无法生成额度配置")?;
        crate::model::atomic_write(&dir.join("ai-quota.json"),&raw).map_err(|_|"无法保存额度配置，原账号未变更".into())
    }
    pub fn add(&mut self,provider:Provider,alias:String,source:PathBuf)->Result<(),String>{
        if provider.api_key(){return Err("请使用 API Key 连接，无需登录 JSON".into());}
        if provider==Provider::ZCode{return Err(ZCODE_RECONNECT.into());}
        if provider==Provider::Antigravity{return Err("请从当前 Antigravity CLI 登录连接".into());}
        if provider==Provider::Kiro{return kiro::add(self,&source,&alias);}
        if provider==Provider::WorkBuddy{return Err("请使用浏览器连接 WorkBuddy".into());}
        if provider==Provider::DeepSeek{return Err("请使用 API Key 连接 DeepSeek".into());}
        if provider==Provider::Gemini{return Err("请使用浏览器或 Cookie 连接 Gemini 网页账号".into());}
        if provider==Provider::Doubao{return Err("请使用浏览器或 Cookie 连接豆包网页账号".into());}
        if provider==Provider::GrokBot{return self.import_grok(&source,&alias).map(|_|());}
        if provider==Provider::Claude{return self.import_claude(&source,&alias).map(|_|());}
        if !source.is_file(){return Err("请选择已有的登录 JSON 文件".into());}
        let auth=credentials(provider,&source)?;
        if self.accounts.iter().filter(|a|a.provider==provider).any(|a|account_credentials(a).is_ok_and(|existing|same_login(&existing,&auth))){return Err("这个账号已经添加".into());}
        let path=fs::canonicalize(&source).unwrap_or(source);
        if self.accounts.iter().any(|a|a.provider==provider && a.source.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy())){return Err("这个登录文件已经添加".into());}
        let next=self.accounts.iter().filter(|a|a.provider==provider).count()+1;
        let alias=if alias.trim().is_empty(){format!("{} · 账号 {}",provider.name(),next)}else{alias.trim().to_owned()};
        let id=format!("{}-{}",provider.name(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        let pinned=self.accounts.is_empty();if pinned{self.selected=id.clone();}
        self.accounts.push(Account{id,provider,alias,source:path,slot:None,enabled:true,pinned});Ok(())
    }
    pub(crate) fn connect_grok(&mut self,slot:String,alias:String){
        if let Some(a)=self.accounts.iter_mut().find(|a|a.provider==Provider::GrokBot && a.slot.as_deref()==Some(&slot)){
            a.source=PathBuf::new();a.enabled=true;if !alias.trim().is_empty(){a.alias=alias;}self.selected=a.id.clone();return;
        }
        let id=format!("GrokBot-{slot}");let pinned=self.pinned_indices().len()<3;
        let alias=if alias.trim().is_empty(){format!("Grok Bot · 账号 {}",self.accounts.iter().filter(|a|a.provider==Provider::GrokBot).count()+1)}else{alias};
        self.selected=id.clone();self.accounts.push(Account{id,provider:Provider::GrokBot,alias,source:PathBuf::new(),slot:Some(slot),enabled:true,pinned});
    }
    pub(crate) fn connect_workbuddy(&mut self,slot:String,alias:String)->String{
        if let Some(a)=self.accounts.iter_mut().find(|a|a.provider==Provider::WorkBuddy && a.slot.as_deref()==Some(&slot)){
            a.enabled=true;if !alias.trim().is_empty(){a.alias=alias;}self.selected=a.id.clone();return a.id.clone();
        }
        let id=format!("WorkBuddy-{slot}");let pinned=true;
        self.selected=id.clone();self.accounts.push(Account{id:id.clone(),provider:Provider::WorkBuddy,alias,source:PathBuf::new(),slot:Some(slot),enabled:true,pinned});id
    }
    pub(crate) fn connect_antigravity(&mut self, alias: &str) -> Result<String, String> {
        let source = antigravity::discover().ok_or(antigravity::CLI_MISSING)?;
        Ok(self.bind_antigravity(alias, source))
    }
    fn bind_antigravity(&mut self, alias: &str, source: PathBuf) -> String {
        let slot = Some(format!(
            "cli-{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
        ));
        if let Some(account) = self.accounts.iter_mut().find(|a| a.provider == Provider::Antigravity) {
            account.source = source;
            account.slot = slot;
            if !alias.trim().is_empty() {
                account.alias = alias.trim().into();
            }
            self.selected = account.id.clone();
            return account.id.clone();
        }
        let id = "Antigravity-CLI".to_owned();
        let alias = if alias.trim().is_empty() { "Antigravity".into() } else { alias.trim().into() };
        self.selected = id.clone();
        self.accounts.push(Account {
            id: id.clone(), provider: Provider::Antigravity, alias, source, slot, enabled: true, pinned: false,
        });
        id
    }
    pub(crate) fn connect_gemini(&mut self,slot:String,alias:String)->String{
        if let Some(a)=self.accounts.iter_mut().find(|a|a.provider==Provider::Gemini && a.slot.as_deref()==Some(&slot)){
            a.enabled=true;if !alias.trim().is_empty(){a.alias=alias;}self.selected=a.id.clone();return a.id.clone();
        }
        let id=format!("Gemini-{slot}");let pinned=self.pinned_indices().len()<3;
        self.selected=id.clone();self.accounts.push(Account{id:id.clone(),provider:Provider::Gemini,alias,source:PathBuf::new(),slot:Some(slot),enabled:true,pinned});id
    }
    pub(crate) fn import_grok(&mut self,path:&Path,alias:&str)->Result<usize,String>{
        let profiles=grok::profiles(path)?;let path=fs::canonicalize(path).unwrap_or_else(|_|path.to_owned());let mut added=0;
        for profile in profiles{
            if self.accounts.iter().any(|a|a.provider==Provider::GrokBot && a.slot.as_deref()==Some(&profile.slot)){continue;}
            let id=format!("GrokBot-{}",profile.slot);let pinned=self.pinned_indices().len()<3;if self.accounts.is_empty(){self.selected=id.clone();}
            let label=if alias.trim().is_empty(){profile.label}else{format!("{alias} · {}",added+1)};
            self.accounts.push(Account{id,provider:Provider::GrokBot,alias:label,source:path.clone(),slot:Some(profile.slot),enabled:true,pinned});added+=1;
        }
        Ok(added)
    }
    fn import_claude(&mut self,path:&Path,alias:&str)->Result<usize,String>{
        let path=claude::local_source(path);let profiles=claude::profiles(&path)?;let path=fs::canonicalize(&path).unwrap_or_else(|_|path.parent().and_then(|p|fs::canonicalize(p).ok()).and_then(|p|path.file_name().map(|name|p.join(name))).unwrap_or_else(||path.clone()));let mut added=0;
        for profile in profiles{
            if let Some(existing)=self.accounts.iter_mut().find(|a|a.provider==Provider::Claude&&a.slot.as_deref()==Some(&profile.slot)){
                if claude::fetch(existing).is_err(){existing.source=path.clone();}continue;
            }
            if let Some(existing)=self.accounts.iter_mut().find(|a|a.provider==Provider::Claude&&a.slot.is_none()&&claude::local_source(&a.source)==path){existing.source=path.clone();existing.slot=Some(profile.slot);continue;}
            let id=format!("ClaudeLocal-{}",profile.slot);let pinned=self.accounts.is_empty();if pinned{self.selected=id.clone();}
            let label=if alias.trim().is_empty(){profile.label}else{alias.trim().to_owned()};
            self.accounts.push(Account{id,provider:Provider::Claude,alias:label,source:path.clone(),slot:Some(profile.slot),enabled:true,pinned});added+=1;
        }
        Ok(added)
    }
    pub(crate) fn connect_claude_code(&mut self,alias:&str)->Result<usize,String>{
        let path=claude::code_path();claude::install_code_collector(&path)?;self.import_claude(&path,alias)
    }
    pub(crate) fn connect_claude_desktop(&mut self,alias:&str)->Result<usize,String>{
        let roaming=std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();let local=std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();let mut added=0;let mut found=false;let mut error="请先打开 Claude 桌面版并查看用量".to_string();
        for path in claude::paths(&roaming,&local){match self.import_claude(&path,alias){Ok(n)=>{added+=n;found=true;},Err(e)=>error=e}}
        if found{Ok(added)}else{Err(error)}
    }
    pub fn discover(&mut self)->Discovery {
        let home=std::env::var_os("USERPROFILE").or_else(||std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default();
        let mut candidates=vec![(Provider::Codex,home.join(".codex/auth.json")),(Provider::Claude,claude::code_path()),(Provider::Kimi,home.join(".kimi/credentials/kimi-code.json")),(Provider::Kimi,home.join(".kimi-code/credentials/kimi-code.json")),(Provider::Kiro,home.join(".aws/sso/cache/kiro-auth-token.json"))];
        if let Some(dir)=std::env::var_os("CODEX_HOME").filter(|s|!s.is_empty()){candidates.push((Provider::Codex,PathBuf::from(dir).join("auth.json")));}
        candidates.extend(self.accounts.iter().filter(|a|matches!(a.provider,Provider::Codex|Provider::Kimi)||(a.provider==Provider::Claude&&a.slot.is_none())).map(|a|(a.provider,a.source.clone())));
        let before=self.accounts.len();
        let mut notes=self.discover_files(&candidates);
        if let (Some(roaming),Some(local))=(std::env::var_os("APPDATA"),std::env::var_os("LOCALAPPDATA")){
            for path in claude::paths(Path::new(&roaming),Path::new(&local)){
                if claude::is_desktop(&path){if let Err(error)=self.import_claude(&path,""){notes.push(error);}}
            }
        }
        if let Some(path)=grok::native_path(){if let Err(error)=self.import_grok(&path,""){notes.push(error);}}
        notes.sort();notes.dedup();Discovery{added:self.accounts.len()-before,notes}
    }
    fn discover_files(&mut self,candidates:&[(Provider,PathBuf)])->Vec<String>{
        let mut notes=Vec::new();
        for (provider,path) in candidates.iter().filter(|(_,p)|p.is_file()){
            if *provider==Provider::Claude{if let Err(error)=self.import_claude(path,""){notes.push(error);}continue;}
            if *provider==Provider::Kiro{
                let source=fs::canonicalize(path).unwrap_or_else(|_|path.clone());
                if !self.accounts.iter().any(|a|a.provider==Provider::Kiro&&a.source==source){if let Err(e)=kiro::add(self,path,""){notes.push(e);}}
                continue;
            }
            let auth=match credentials(*provider,path){Ok(auth)=>auth,Err(error)=>{notes.push(format!("{}：{error}",provider.name()));continue;}};
            if let Some(existing)=self.accounts.iter_mut().filter(|a|a.provider==*provider).find(|a|account_credentials(a).is_ok_and(|old|same_login(&old,&auth))){
                if auth.stamp>fs::metadata(&existing.source).and_then(|m|m.modified()).ok(){existing.source=fs::canonicalize(path).unwrap_or_else(|_|path.clone());}
                continue;
            }
            let next=self.accounts.iter().filter(|a|a.provider==*provider).count()+1;
            if let Err(error)=self.add(*provider,format!("{} · 本机 {}",provider.name(),next),path.clone()){notes.push(format!("{}：{error}",provider.name()));}
        }
        notes
    }
    pub fn selected_index(&self)->Option<usize>{self.accounts.iter().position(|a|a.id==self.selected && a.enabled).or_else(||self.accounts.iter().position(|a|a.enabled))}
    pub fn move_account(&mut self,from:&str,to:&str){
        if let (Some(source),Some(target))=(self.accounts.iter().position(|a|a.id==from),self.accounts.iter().position(|a|a.id==to)){
            let account=self.accounts.remove(source);self.accounts.insert(target,account);
        }
    }
    pub fn ordered_indices(&self,pinned:bool)->Vec<usize>{let mut indices:Vec<_>=self.accounts.iter().enumerate().filter_map(|(i,a)|(a.enabled && (!pinned||a.pinned)).then_some(i)).collect();indices.sort_by_key(|i|match self.accounts[*i].provider{Provider::WorkBuddy=>1,Provider::DeepSeek=>2,_=>0});indices}
    pub fn pinned_indices(&self)->Vec<usize>{self.ordered_indices(true)}
    pub fn reconnect_deepseek(&mut self,id:&str,slot:String,alias:String)->Result<String,String>{
        if self.accounts.iter().any(|a|a.id!=id&&a.provider==Provider::DeepSeek&&a.slot.as_deref()==Some(&slot)){return Err("这把 API Key 已连接到另一个账号".into());}
        let account=self.accounts.iter_mut().find(|a|a.id==id&&a.provider==Provider::DeepSeek).ok_or("原账号已移除，请重新添加")?;
        account.slot=Some(slot);account.alias=alias;self.selected=id.into();Ok(id.into())
    }
    pub fn connect_deepseek(&mut self,slot:String,alias:String)->String{
        if let Some(a)=self.accounts.iter_mut().find(|a|a.provider==Provider::DeepSeek&&a.slot.as_deref()==Some(&slot)){a.alias=alias;a.enabled=true;self.selected=a.id.clone();return a.id.clone();}
        let id=format!("DeepSeek-{slot}");self.selected=id.clone();self.accounts.push(Account{id:id.clone(),provider:Provider::DeepSeek,alias,source:PathBuf::new(),slot:Some(slot),enabled:true,pinned:true});id
    }
}
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize,serde::Deserialize)]
pub struct Window {pub label:String,pub seconds:Option<i64>,pub remaining:f32,pub reset:Option<i64>,
    /// 积分型额度的具体数值（例如 Kiro 的点数）；有值时界面显示数值而不是百分比。
    #[serde(default)]pub amount:Option<Amount>}
/// 周期额度的绝对数值：剩余量与总额。百分比仍然用于绘制进度，数值用于文字。
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize,serde::Deserialize)]
pub struct Amount {pub remaining:f64,pub limit:f64}
impl Amount {
    pub fn new(remaining:f64,limit:f64)->Self{let limit=limit.max(0.0);Self{remaining:remaining.clamp(0.0,limit),limit}}
    /// 常驻栏剩余点数：三位数以上取整。
    pub fn short(&self)->String{if self.remaining>=100.0{format!("{:.0}",self.remaining)}else{number_text(self.remaining)}}
    /// 列表与提示里的完整写法：剩余 / 总额。
    pub fn full(&self)->String{format!("{} / {}",number_text(self.remaining),number_text(self.limit))}
}
fn number_text(v:f64)->String{let digits=if v<1.0{2}else{1};let factor=10f64.powi(digits);let rounded=(v*factor).round()/factor;if rounded>=1000.0||rounded.fract()==0.0{format!("{rounded:.0}")}else{format!("{rounded:.digits$}",digits=digits as usize)}}
impl Window {
    pub(crate) fn display_label(&self)->Cow<'_,str> {display_label(&self.label)}
    /// 剩余量的书面写法：数值型额度给出“剩余 / 总额”，其余给出百分比。
    pub fn value_text(&self)->String{self.amount.as_ref().map(Amount::full).unwrap_or_else(||{
        if self.remaining>0.0 && self.remaining<1.0{"<1%".into()}else{format!("{:.0}%",self.remaining)}
    })}
    /// 一句话额度摘要，用于小岛提示与设置页。
    pub fn summary(&self)->String{crate::tr!("{}剩余 {}", "{} · {} left";self.display_label(),self.value_text())}
}

/// 翻译内置周期和额度标签，保留缓存及服务返回的名称。
pub(crate) fn display_label(label:&str)->Cow<'_,str>{
    if !crate::locale::is_english() {return label.into();}
    let (prefix,title)=label.rsplit_once(" · ").unwrap_or(("",label));
    let prefix=match prefix {"活动"=>"Event","额外额度"=>"Additional",prefix=>prefix};
    let english=match title {
        "今日" | "今天"=>"Today",
        "每周" | "本周"=>"Weekly",
        "每月" | "本月"=>"Monthly",
        "滚动"=>"Rolling",
        "订阅额度"=>"Plan quota",
        "额度周期"=>"Quota period",
        "当前周期"=>"Current period",
        "本月总额度"=>"Monthly total",
        "本月编程"=>"Monthly coding",
        "月度额度"=>"Monthly quota",
        "共享周额度"=>"Shared weekly quota",
        "活动额度"=>"Event quota",
        "其他额度"=>"Other quota",
        "额外额度"=>"Additional quota",
        "可用点数"=>"Available credits",
        "试用额度"=>"Trial credits",
        "赠送 / 加购额度"=>"Bonus / purchased credits",
        "超额上限余量"=>"Overage left",
        "工具调用" | "工具额度"=>"Tool quota",
        "账户余额"=>"Account balance",
        "余额"=>"Balance",
        "剩余额度"=>"Remaining quota",
        "令牌额度"=>"Token quota",
        "计费额度"=>"Billing quota",
        "总额度"=>"Total quota",
        _=>{
            for (suffix,unit) in [(" 小时","h"),(" 分钟","m"),(" 天","d")] {
                if let Some(stem)=title.strip_suffix(suffix) {
                    let number=stem.rsplit_once(' ').map_or(stem,|(_,n)|n);
                    if number.parse::<u64>().is_ok(){
                        return if prefix.is_empty(){format!("{stem}{unit}").into()}
                        else{format!("{prefix} · {stem}{unit}").into()};
                    }
                }
            }
            for (suffix,english) in [(" 本周"," Weekly"),(" 每周"," Weekly")] {
                if let Some(name)=title.strip_suffix(suffix) {
                    return if prefix.is_empty(){format!("{name}{english}").into()}
                    else{format!("{prefix} · {name}{english}").into()};
                }
            }
            return label.into();
        }
    };
    if prefix.is_empty(){english.into()}else{format!("{prefix} · {english}").into()}
}
#[derive(Clone, Debug, Default)]
#[derive(serde::Serialize,serde::Deserialize)]
pub struct Snapshot {#[serde(default)]pub kiro:Option<kiro::Details>,pub plan:String,pub windows:Vec<Window>,pub extra:Vec<Window>,pub at:i64,pub wallet:Option<deepseek::Wallet>,pub credits:Option<workbuddy::Credits>,#[serde(default)] pub relay:Option<relay::Quota>,#[serde(default,skip_serializing_if="Option::is_none")] pub antigravity:Option<antigravity::Details>}
impl Account {
    pub(crate) fn can_refresh(&self)->bool{self.enabled&&self.provider!=Provider::ZCode}

    pub(crate) fn cache_identity_marker(&self)->Value {
        if claude::is_desktop(&self.source){json!(2)}else{json!(true)}
    }
    pub(crate) fn cached_snapshot(&self,cache:&Value)->Option<Snapshot>{
        if matches!(self.provider,Provider::ZCode|Provider::Antigravity){return None;}
        let entry=&cache[&self.id];
        if entry["provider"].as_str()!=Some(self.provider.name()) || entry["slot"].as_str()!=self.slot.as_deref(){return None;}
        if self.provider.api_key() && entry["source"].as_str()!=self.source.to_str(){return None;}
        if self.provider==Provider::Claude && (entry["source"].as_str()!=self.source.to_str() || entry["local_identity_checked"]!=self.cache_identity_marker()){return None;}
        let snapshot:Snapshot=serde_json::from_value(entry["snapshot"].clone()).ok()?;
        if self.provider==Provider::Kiro && (self.slot.is_none()||entry["source"].as_str()!=self.source.to_str()||kiro::check_owner(self,&snapshot).is_err()){return None;}
        (snapshot.at>0 && !snapshot.wallet.as_ref().is_some_and(|w|w.balances.is_empty())).then_some(snapshot)
    }
}
impl Snapshot {
    pub(crate) fn antigravity_windows(&self) -> Vec<&Window> {
        let mut all: Vec<_> = self.windows.iter().chain(&self.extra).collect();
        all.sort_by(|a,b| a.remaining.total_cmp(&b.remaining)
            .then_with(|| a.seconds.unwrap_or(i64::MAX).cmp(&b.seconds.unwrap_or(i64::MAX))));
        all
    }
    pub fn rings(&self)->Vec<&Window>{
        if self.antigravity.is_some(){return self.antigravity_windows().into_iter().take(2).collect();}
        let mut all:Vec<_>=self.windows.iter().collect();all.sort_by_key(|w|w.seconds.unwrap_or(i64::MAX));all.truncate(2);all
    }
}
fn number(v:&Value)->Option<f64>{v.as_f64().or_else(||v.as_str()?.parse().ok()).filter(|n|n.is_finite())}
fn reset(v:&Value)->Option<i64>{v.as_i64().filter(|n|*n>0).or_else(||chrono::DateTime::parse_from_rfc3339(v.as_str()?).ok().map(|d|d.timestamp()))}
fn cadence(seconds:Option<i64>)->String{match seconds{Some(18000)=>"5 小时".into(),Some(604800)=>"本周".into(),Some(86400)=>"今日".into(),Some(s)if s>0 && s%86400==0=>format!("{} 天",s/86400),Some(s)if s>0 && s%3600==0=>format!("{} 小时",s/3600),Some(s)if s>0=>format!("{} 分钟",s/60),_=>"额度周期".into()}}
fn codex_window(v:&Value)->Option<Window>{
    let used=number(&v["used_percent"])?;let seconds=v["limit_window_seconds"].as_i64().filter(|s|*s>0);
    Some(Window{label:cadence(seconds),seconds,remaining:(100.0-used).clamp(0.0,100.0) as f32,reset:reset(&v["reset_at"]),amount:None})
}
pub fn parse(provider:Provider,v:&Value)->Result<Snapshot,String>{
    if provider.api_key(){return Err("请使用对应服务的地区及协议解析额度".into());}
    if provider==Provider::WorkBuddy{return workbuddy::parse(v);}
    if provider==Provider::DeepSeek{return deepseek::parse(v);}
    if provider==Provider::GrokBot{return grok::parse(v);}
    if provider==Provider::Gemini{return gemini::parse(v);}
    if provider==Provider::Kiro{return kiro::parse(v);}
    if provider==Provider::Doubao{return doubao::parse(v);}
    let mut s=Snapshot{plan:v["plan_type"].as_str().unwrap_or_default().into(),at:chrono::Utc::now().timestamp(),..Default::default()};
    match provider {
        Provider::Codex=>{
            let rate=&v["rate_limit"];if !rate.is_object(){return Err("服务没有返回额度信息".into());}
            for key in ["primary_window","secondary_window"]{if !rate[key].is_null(){let w=codex_window(&rate[key]).ok_or("额度字段不完整，暂时无法判断周期")?;s.windows.push(w);}}
            for a in v["additional_rate_limits"].as_array().into_iter().flatten(){
                for key in ["primary_window","secondary_window"]{if let Some(mut w)=codex_window(&a["rate_limit"][key]){let label=a["limit_name"].as_str().or_else(||a["limit_id"].as_str()).unwrap_or("额外额度");w.label=format!("{label} · {}",w.label);s.extra.push(w);}}
            }
        }
        Provider::Claude=>{
            for(key,seconds)in [("five_hour",18000),("seven_day",604800)]{if let Some(used)=number(&v[key]["utilization"]){s.windows.push(Window{label:cadence(Some(seconds)),seconds:Some(seconds),remaining:(100.0-used).clamp(0.0,100.0) as f32,reset:reset(&v[key]["resets_at"]),amount:None});}}
        }
        Provider::Kimi=>{
            if let Some(usages)=v["usages"].as_object(){
                for (key,label,seconds) in [("limit_5h","5 小时",Some(18000)),("limit_7d","本周",Some(604800)),("limit_month_total","本月总额度",None),("limit_month_code","本月编程",None)]{
                    let Some(entry)=usages.get(key) else{continue;};
                    let Some(used)=number(&entry["used_ratio"]).filter(|n|(0.0..=1.0).contains(n)) else{continue;};
                    s.windows.push(Window{label:label.into(),seconds,remaining:((1.0-used)*100.0) as f32,reset:reset(&entry["reset_time"]),amount:None});
                }
                if !s.windows.is_empty(){return Ok(s);}
            }
            if v.as_object().is_some_and(|o|o.is_empty()){return Err("Kimi 已登录，官网暂未返回周期额度".into());}
            let section=|v:&Value,seconds:Option<i64>|->Option<Window>{let limit=number(&v["limit"])?;if limit<=0.0{return None;}let remaining=number(&v["remaining"]).or_else(||Some(limit-number(&v["used"])?))?;Some(Window{label:cadence(seconds),seconds,remaining:(remaining/limit*100.0).clamp(0.0,100.0) as f32,reset:reset(&v["resetTime"]),amount:None})};
            if let Some(w)=section(&v["usage"],Some(604800)){s.windows.push(w);}
            for limit in v["limits"].as_array().into_iter().flatten(){let duration=limit["window"]["duration"].as_i64();let unit=limit["window"]["timeUnit"].as_str().unwrap_or_default();let factor=match unit{"TIME_UNIT_MINUTE"=>Some(60),"TIME_UNIT_HOUR"=>Some(3600),"TIME_UNIT_DAY"=>Some(86400),"TIME_UNIT_SECOND"=>Some(1),_=>None};let seconds=duration.zip(factor).and_then(|(d,f)|d.checked_mul(f));if let Some(w)=section(&limit["detail"],seconds){if !s.windows.iter().any(|old|old.seconds==w.seconds){s.windows.push(w);}}}
        }
        _=>unreachable!(),
    }
    if s.windows.is_empty(){return Err("服务未提供周期额度，暂不绘制进度".into());}
    s.windows.sort_by_key(|w|w.seconds.unwrap_or(i64::MAX));Ok(s)
}

pub const KIMI_RELOGIN:&str="登录已失效，请在 Kimi Code 重新登录";
struct Credential {token:String,account_id:Option<String>,identity:Option<String>,expires_at:Option<f64>,stamp:Option<std::time::SystemTime>}
fn same_login(a:&Credential,b:&Credential)->bool{a.token==b.token||a.identity.as_ref().zip(b.identity.as_ref()).is_some_and(|(a,b)|a==b)}
fn login_json(path:&Path)->Result<Value,String>{
    let raw=fs::read(path).map_err(|_|"无法读取登录文件".to_string())?;
    serde_json::from_slice(raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw)).map_err(|_|"登录文件不是有效的 JSON".into())
}
fn account_credentials(account:&Account)->Result<Credential,String>{
    credentials(account.provider,&account.source)
}
fn credentials(provider:Provider,path:&Path)->Result<Credential,String>{
    if provider.api_key(){return Err("API Key 账号不读取登录文件".into());}
    if provider==Provider::Claude{return Err("Claude 仅使用本地用量记录，不读取登录令牌".into());}
    let root=login_json(path)?;
    let v=if provider==Provider::Codex{root.get("auth_json").unwrap_or(&root)}else{&root};
    let token=match provider{Provider::Codex=>v.pointer("/tokens/access_token").or_else(||v.get("access_token")),Provider::Kimi=>v.get("access_token"),_=>None}.and_then(Value::as_str).filter(|s|!s.trim().is_empty()).ok_or("未找到订阅账号的登录凭据，请选择对应工具的登录文件")?.to_owned();
    let claims=token.split('.').nth(1).and_then(|b|base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(b).ok()).and_then(|b|serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
    let account_id=v.pointer("/tokens/account_id").or_else(||v.get("account_id")).and_then(Value::as_str).or_else(||claims.pointer("/https:~1~1api.openai.com~1auth/chatgpt_account_id").and_then(Value::as_str)).filter(|s|!s.is_empty()).map(str::to_owned);
    let identity=match provider{
        Provider::Codex=>account_id.as_ref().zip(claims.pointer("/https:~1~1api.openai.com~1auth/chatgpt_user_id").or_else(||claims.get("sub")).and_then(Value::as_str).filter(|s|!s.is_empty())).map(|(account,user)|format!("{account}:{user}")),
        Provider::Kimi=>claims.get("user_id").or_else(||claims.get("sub")).and_then(Value::as_str).filter(|s|!s.is_empty()).map(str::to_owned),
        Provider::Kiro=>v.get("profileArn").and_then(Value::as_str).filter(|s|!s.is_empty()).map(str::to_owned),
        _=>None,
    };
    let expires_at=if provider==Provider::Kimi {
        number(&v["expires_at"]).filter(|at|*at!=0.0).or_else(||number(&claims["exp"]))
    }else{None};
    Ok(Credential{token,account_id,identity,expires_at,stamp:fs::metadata(path).and_then(|m|m.modified()).ok()})
}
pub struct Event {pub id:String,pub result:Result<Snapshot,String>}
#[derive(Default)]
struct Pending {accounts:Option<Vec<Account>>,running:bool,cooldowns:HashMap<(String,Option<String>,PathBuf),(Instant,String)>}
type PendingAccounts = std::sync::Arc<std::sync::Mutex<Pending>>;
fn service_group(provider:Provider)->usize{match provider{Provider::DeepSeek=>1,Provider::WorkBuddy=>2,Provider::OpenCodeGo=>3,Provider::MiniMax=>4,Provider::Glm=>5,Provider::NewApi|Provider::RelayGeneral|Provider::RelayCustom=>6,Provider::OneApi=>7,Provider::Sub2Api=>8,Provider::Kiro=>9,Provider::Antigravity=>10,_=>0}}
struct Worker {pending:PendingAccounts,wake:mpsc::SyncSender<()>}
pub struct Service {
    workers:HashMap<usize,Worker>,
    results:mpsc::Sender<(Account,Result<Snapshot,String>)>,
    rx:mpsc::Receiver<(Account,Result<Snapshot,String>)>,
}
impl Service {
    pub fn start()->Self{let(results,rx)=mpsc::channel();Self{workers:HashMap::new(),results,rx}}
    pub fn refresh(&mut self,accounts:Vec<Account>)->bool{self.refresh_with(accounts,fetch)}
    fn refresh_with(&mut self,accounts:Vec<Account>,run:impl Fn(&ureq::Agent,&Account)->Result<Snapshot,(String,u64)>+Clone+Send+'static)->bool{
        let mut groups:Vec<Vec<Account>>=(0..11).map(|_|Vec::new()).collect();
        for account in accounts.into_iter().filter(Account::can_refresh){groups[service_group(account.provider)].push(account);}
        for (group,accounts) in groups.into_iter().enumerate(){
            if let Some(worker)=self.workers.get(&group){
                let Ok(mut pending)=worker.pending.lock()else{return false;};
                if pending.running {
                    pending.accounts=Some(accounts);
                    if matches!(worker.wake.try_send(()),Err(mpsc::TrySendError::Disconnected(_))){return false;}
                    continue;
                }
            }
            if accounts.is_empty(){continue;}
            // 停用后保留退避记录，重新启用时仍尊重服务器的限流时间。
            let pending=self.workers.get(&group).map(|worker|worker.pending.clone()).unwrap_or_default();
            {let Ok(mut next)=pending.lock()else{return false;};next.accounts=Some(accounts);next.running=true;}
            let next=pending.clone();let results=self.results.clone();let run=run.clone();
            let(wake,requests)=mpsc::sync_channel::<()>(1);
            let spawned=std::thread::Builder::new().name("daozai-quota".into()).spawn(move||{
                while requests.recv().is_ok(){
                    let accounts={
                        let Ok(mut state)=next.lock()else{break;};
                        let Some(accounts)=state.accounts.take()else{continue;};
                        if accounts.is_empty(){state.running=false;return;}
                        state.cooldowns.retain(|_,(until,_)|*until>Instant::now());accounts
                    };
                    let agent=http_agent();
                    for account in accounts {
                        let key=(account.id.clone(),account.slot.clone(),account.source.clone());
                        let cooldown={
                            let Ok(state)=next.lock()else{break;};
                            if state.accounts.as_ref().is_some_and(Vec::is_empty){break;}
                            state.cooldowns.get(&key).filter(|(until,_)|*until>Instant::now()).map(|(_,message)|message.clone())
                        };
                        if let Some(message)=cooldown{if results.send((account,Err(message))).is_err(){return;}continue;}
                        let result=run(&agent,&account);
                        if let Err((message,wait))=&result{if *wait>0{
                            if let Ok(mut state)=next.lock(){state.cooldowns.insert(key,(Instant::now()+Duration::from_secs((*wait).min(3600)),message.clone()));}
                        }}
                        if results.send((account,result.map_err(|e|e.0))).is_err(){return;}
                    }
                }
                if let Ok(mut state)=next.lock(){state.running=false;}
            });
            if spawned.is_err(){if let Ok(mut state)=pending.lock(){state.running=false;}return false;}
            self.workers.insert(group,Worker{pending,wake});
            // 信号与最新请求合并；关闭时只等在途请求，不积累新的线程。
            let _=self.workers[&group].wake.try_send(());
        }
        true
    }
    pub fn try_recv(&self,config:&Config)->Option<Event>{
        while let Ok((source,result))=self.rx.try_recv(){
            if config.enabled && config.accounts.iter().any(|a|a.enabled&&a.id==source.id&&a.provider==source.provider&&a.source==source.source&&a.slot==source.slot){
                return Some(Event{id:source.id,result});
            }
        }
        None
    }
}
pub(crate) fn http_agent()->ureq::Agent{
    http_agent_with_connect_timeout(Duration::from_secs(30))
}
fn http_agent_with_connect_timeout(timeout:Duration)->ureq::Agent{
    let mut builder=ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).timeout_connect(timeout).redirects(0);
    let proxy=["HTTPS_PROXY","https_proxy","ALL_PROXY","all_proxy","HTTP_PROXY","http_proxy"].iter().find_map(|key|std::env::var(key).ok().filter(|s|!s.is_empty())).or_else(system_proxy);
    if let Some(proxy)=proxy.and_then(|s|ureq::Proxy::new(s).ok()){builder=builder.proxy(proxy);}
    builder.build()
}
#[cfg(not(windows))] pub(crate) fn system_proxy()->Option<String>{None}
#[cfg(windows)] pub(crate) fn system_proxy()->Option<String>{
    use windows::{core::w,Win32::System::Registry::{RegGetValueW,HKEY_CURRENT_USER,RRF_RT_REG_DWORD,RRF_RT_REG_SZ}};
    let key=w!("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings");let mut enabled=0u32;let mut size=4u32;
    unsafe{if RegGetValueW(HKEY_CURRENT_USER,key,w!("ProxyEnable"),RRF_RT_REG_DWORD,None,Some((&mut enabled as *mut u32).cast()),Some(&mut size)).is_err() || enabled==0{return None;}}
    let mut buffer=[0u16;1024];size=(buffer.len()*2) as u32;
    unsafe{if RegGetValueW(HKEY_CURRENT_USER,key,w!("ProxyServer"),RRF_RT_REG_SZ,None,Some(buffer.as_mut_ptr().cast()),Some(&mut size)).is_err(){return None;}}
    let text=String::from_utf16_lossy(&buffer[..buffer.iter().position(|v|*v==0).unwrap_or(buffer.len())]);
    let server=if text.contains('='){text.split(';').find_map(|s|s.trim().strip_prefix("https=")).or_else(||text.split(';').find_map(|s|s.trim().strip_prefix("http=")))?}else{text.trim()};
    if server.is_empty(){None}else if server.contains("://"){Some(server.into())}else{Some(format!("http://{server}"))}
}
fn fetch(agent:&ureq::Agent,account:&Account)->Result<Snapshot,(String,u64)>{
    if account.provider.api_key(){return api::fetch(agent,account);}
    if account.provider==Provider::Claude{return claude::fetch(account).map_err(|e|(e,0));}
    if account.provider==Provider::ZCode{return Err((ZCODE_RECONNECT.into(),0));}
    if account.provider==Provider::WorkBuddy{return workbuddy::fetch(agent,account);}
    if account.provider==Provider::DeepSeek{return deepseek::fetch(agent,account);}
    if account.provider==Provider::GrokBot{return grok::fetch(agent,account);}
    if account.provider==Provider::Gemini{return gemini::fetch(agent,account);}
    if account.provider==Provider::Kiro{return kiro::fetch(agent,account);}
    if account.provider==Provider::Doubao{return doubao::fetch(agent,account);}
    if account.provider==Provider::Antigravity{return antigravity::fetch(&account.source);}
    let url=match account.provider{Provider::Codex=>"https://chatgpt.com/backend-api/wham/usage",Provider::Kimi=>"https://api.kimi.com/coding/v1/usages",_=>unreachable!()};
    fetch_subscription_at(agent,account,url)
}
fn fetch_subscription_at(agent:&ureq::Agent,account:&Account,url:&str)->Result<Snapshot,(String,u64)>{
    let auth=account_credentials(account).map_err(|e|(e,0))?;
    if auth.expires_at.is_some_and(|at|at<=chrono::Utc::now().timestamp_millis() as f64/1000.0){
        return Err((KIMI_RELOGIN.into(),0));
    }
    let user_agent=if account.provider==Provider::Kimi{concat!("Daozai/",env!("CARGO_PKG_VERSION"))}else{"codex-cli/Daozai"};
    let mut req=agent.get(url).set("Authorization",&format!("Bearer {}",auth.token)).set("Accept","application/json").set("User-Agent",user_agent);
    if account.provider==Provider::Codex{if let Some(id)=&auth.account_id{req=req.set("ChatGPT-Account-Id",id);}}
    let response=req.call().map_err(|e|match e{
        ureq::Error::Status(401,_) if account.provider==Provider::Kimi=>(KIMI_RELOGIN.into(),0),
        ureq::Error::Status(403,_) if account.provider==Provider::Kimi=>("当前账号没有查询 Kimi Code 订阅额度的权限".into(),0),
        ureq::Error::Status(401|403,_)=>("登录已失效或权限不足，请在对应工具中重新登录".into(),0),
        ureq::Error::Status(429,r)=>("请求过于频繁，稍后自动重试".into(),r.header("Retry-After").and_then(|s|s.parse().ok()).unwrap_or(180).clamp(30,3600)),
        ureq::Error::Status(n,_)=>(format!("额度服务暂不可用（{n}）"),60),
        _=>("无法连接额度服务，请检查网络或代理".into(),30),
    })?;
    let mut body=String::new();response.into_reader().take(1024*1024).read_to_string(&mut body).map_err(|_|("读取额度响应失败".into(),30))?;
    if auth.stamp!=fs::metadata(&account.source).and_then(|m|m.modified()).ok(){return Err(("登录信息已变化，请刷新额度".into(),0));}
    let value=serde_json::from_str(&body).map_err(|_|("服务没有返回有效的额度数据".into(),60))?;
    parse(account.provider,&value).map_err(|e|(e,60))
}

#[cfg(test)] mod tests {
    use super::*;

    #[test]
    fn antigravity_reconnect_preserves_preferences_and_refuses_old_cache() {
        let mut config = Config::default();
        let id = config.bind_antigravity("当前 CLI", "agy.exe".into());
        config.accounts[0].pinned = true;
        config.accounts[0].enabled = false;
        config.colors.insert(id.clone(), Accent::Blue);
        config.accounts[0].slot = Some("old-connection".into());
        assert_eq!(config.bind_antigravity("", "new-path/agy.exe".into()), id);
        let account = &config.accounts[0];
        assert_eq!(config.accounts.len(), 1);
        assert_eq!(account.alias, "当前 CLI");
        assert!(account.pinned && !account.enabled);
        assert_ne!(account.slot.as_deref(), Some("old-connection"));
        assert_eq!(config.colors[&id], Accent::Blue);
        assert_eq!(Config::from_json(&config.json()), config);
        let cache = json!({(id): {"provider": "Antigravity", "slot": account.slot, "source": account.source,
            "snapshot": Snapshot { at: 1, ..Default::default() }}});
        assert!(account.cached_snapshot(&cache).is_none());
    }
    #[test]
    fn kimi_expired_login_recovers_on_the_next_poll() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let path=std::env::temp_dir().join(format!("daozai-kimi-expiry-{}.json",std::process::id()));
        let expired=json!({"access_token":"old-fixture","expires_at":1234.75}).to_string();
        fs::write(&path,&expired).unwrap();
        let mut config=Config::default();
        config.add(Provider::Kimi,"测试".into(),path.clone()).unwrap();
        let account=&config.accounts[0];
        let agent=ureq::AgentBuilder::new().timeout(Duration::from_secs(1)).build();
        let server=TcpListener::bind("127.0.0.1:0").unwrap();
        let url=format!("http://{}/usage",server.local_addr().unwrap());
        let (message,wait)=fetch_subscription_at(&agent,account,&url).unwrap_err();
        assert!(message.contains("Kimi Code") && message.contains("重新登录"));
        assert_eq!(wait,0);
        server.set_nonblocking(true).unwrap();
        assert_eq!(server.accept().unwrap_err().kind(),std::io::ErrorKind::WouldBlock,"过期凭据不应发出请求");
        server.set_nonblocking(false).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(),expired);

        let responder=std::thread::spawn(move||{
            for status in ["401 Unauthorized","403 Forbidden","429 Too Many Requests","200 OK"]{
                let (mut stream,_)=server.accept().unwrap();
                let reader=BufReader::new(stream.try_clone().unwrap());
                let headers:Vec<_>=reader.lines().map(Result::unwrap).take_while(|line|!line.is_empty()).map(|line|line.to_ascii_lowercase()).collect();
                let body=r#"{"usages":{"limit_5h":{"used_ratio":0.25}}}"#;
                write!(stream,"HTTP/1.1 {status}\r\nRetry-After: 77\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
                if status=="200 OK"{
                    assert!(headers.iter().any(|h|h=="authorization: bearer renewed-fixture"));
                    assert!(headers.iter().any(|h|h==concat!("user-agent: daozai/",env!("CARGO_PKG_VERSION"))));
                }
            }
        });
        fs::write(&path,r#"{"access_token":"legacy-fixture"}"#).unwrap();
        assert_eq!(fetch_subscription_at(&agent,account,&url).unwrap_err(),(KIMI_RELOGIN.into(),0));
        fs::write(&path,r#"{"access_token":"legacy-fixture","expires_at":0}"#).unwrap();
        assert!(fetch_subscription_at(&agent,account,&url).unwrap_err().0.contains("权限"));
        assert_eq!(fetch_subscription_at(&agent,account,&url).unwrap_err().1,77);

        let renewed=json!({"access_token":"renewed-fixture","expires_at":chrono::Utc::now().timestamp()+900}).to_string();
        fs::write(&path,&renewed).unwrap();
        let snapshot=fetch_subscription_at(&agent,account,&url).unwrap();
        assert_eq!(snapshot.rings()[0].remaining,75.0);
        responder.join().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(),renewed);
        fs::remove_file(path).unwrap();
    }
    #[test] fn lightweight_quota_startup_has_no_unused_workers(){
        let mut service=Service::start();assert!(service.workers.is_empty(),"未启用额度来源时不应创建后台线程");
        assert!(service.refresh(vec![]));assert!(service.workers.is_empty());
    }
    #[test] fn api_cache_is_bound_to_endpoint_region_and_credential(){
        let mut account=Account{id:"api-fixture".into(),provider:Provider::MiniMax,alias:"fixture".into(),source:"cn".into(),slot:Some("opaque".into()),enabled:true,pinned:false};
        let cache=json!({"api-fixture":{"provider":"MiniMax","source":"cn","slot":"opaque","snapshot":Snapshot{at:1900000000,..Default::default()}}});
        assert!(account.cached_snapshot(&cache).is_some());
        account.source="global".into();assert!(account.cached_snapshot(&cache).is_none());
        account.source="cn".into();account.slot=Some("new-key".into());assert!(account.cached_snapshot(&cache).is_none());
    }
    #[test] fn old_snapshot_without_relay_field_still_deserializes(){
        let old=json!({"plan":"pro","windows":[],"extra":[],"at":1900000000,"wallet":null,"credits":null});
        assert!(serde_json::from_value::<Snapshot>(old).unwrap().relay.is_none());
    }
    #[test] fn provider_queues_coalesce_without_cross_provider_waits(){
        let(tx,wake)=mpsc::sync_channel(1);let pending=PendingAccounts::default();
        pending.lock().unwrap().running=true;
        let(results,rx)=mpsc::channel();let group=service_group(Provider::NewApi);
        let mut service=Service{workers:HashMap::from([(group,Worker{pending:pending.clone(),wake:tx})]),results,rx};
        let a=Account{id:"old".into(),provider:Provider::NewApi,alias:String::new(),source:"https://relay.example".into(),slot:Some("fixture".into()),enabled:true,pinned:false};
        assert!(service.refresh(vec![a.clone()]));let mut newer=a;newer.id="new".into();
        assert!(service.refresh(vec![newer]));
        assert_eq!(pending.lock().unwrap().accounts.as_ref().unwrap()[0].id,"new");
        assert_eq!(service.workers.len(),1);assert!(wake.try_recv().is_ok());assert!(wake.try_recv().is_err());
    }
    #[test] fn enabled_quota_groups_run_independently_and_reuse_inflight_workers(){
        use std::sync::{Arc,Mutex};
        let account=|id:&str,provider,enabled|Account{id:id.into(),provider,alias:String::new(),source:PathBuf::new(),slot:None,enabled,pinned:false};
        let(started,events)=mpsc::channel();let(release,blocked)=mpsc::channel();let blocked=Arc::new(Mutex::new(blocked));
        let run=move|_:&ureq::Agent,a:&Account|{started.send(a.id.clone()).unwrap();if a.id=="slow"{blocked.lock().unwrap().recv_timeout(Duration::from_secs(3)).unwrap();}Ok(Snapshot::default())};
        let slow=account("slow",Provider::NewApi,true);let fast=account("fast",Provider::OpenCodeGo,true);
        let mut service=Service::start();assert!(service.refresh_with(vec![slow.clone(),fast,account("disabled",Provider::Glm,false)],run.clone()));
        let mut first=[events.recv_timeout(Duration::from_secs(2)).unwrap(),events.recv_timeout(Duration::from_secs(2)).unwrap()];first.sort();assert_eq!(first,["fast","slow"]);
        let group=service_group(Provider::NewApi);let original=service.workers[&group].pending.clone();assert_eq!(service.workers.len(),2);
        let mut outdated=slow.clone();outdated.id="outdated".into();assert!(service.refresh_with(vec![outdated],run.clone()));
        assert!(service.refresh_with(vec![],run.clone()));
        let mut resumed=slow;resumed.id="resumed".into();assert!(service.refresh_with(vec![resumed],run.clone()));
        assert!(Arc::ptr_eq(&original,&service.workers[&group].pending),"在途线程应直接复用，不能随开关切换叠加");
        release.send(()).unwrap();assert_eq!(events.recv_timeout(Duration::from_secs(2)).unwrap(),"resumed");
        assert!(service.refresh_with(vec![],run));
        let deadline=Instant::now()+Duration::from_secs(2);
        while service.workers.values().any(|worker|worker.pending.lock().unwrap().running)&&Instant::now()<deadline{std::thread::sleep(Duration::from_millis(2));}
        assert!(service.workers.values().all(|worker|!worker.pending.lock().unwrap().running));assert!(events.try_recv().is_err());
    }
    #[test] fn stopped_quota_workers_keep_server_backoff_when_reenabled(){
        let mut service=Service::start();let group=service_group(Provider::NewApi);let pending=PendingAccounts::default();
        let account=Account{id:"limited".into(),provider:Provider::NewApi,alias:String::new(),source:PathBuf::new(),slot:None,enabled:true,pinned:false};
        pending.lock().unwrap().cooldowns.insert((account.id.clone(),None,PathBuf::new()),(Instant::now()+Duration::from_secs(60),"限流中".into()));
        let(wake,_)=mpsc::sync_channel(1);service.workers.insert(group,Worker{pending:pending.clone(),wake});
        assert!(service.refresh_with(vec![account.clone()],|_,_|panic!("退避期间不能重新发请求")));
        let c=Config{accounts:vec![account],..Config::default()};let deadline=Instant::now()+Duration::from_secs(2);let mut received=None;
        while Instant::now()<deadline{if let Some(event)=service.try_recv(&c){received=Some(event.result);break;}std::thread::sleep(Duration::from_millis(2));}
        assert_eq!(received.unwrap().unwrap_err(),"限流中");assert!(std::sync::Arc::ptr_eq(&pending,&service.workers[&group].pending));
    }
    #[test] fn late_result_from_replaced_key_is_discarded(){
        let mut c=Config::default();let a=Account{id:"same".into(),provider:Provider::Glm,alias:String::new(),source:"cn".into(),slot:Some("old".into()),enabled:true,pinned:false};
        let mut current=a.clone();current.slot=Some("new".into());c.accounts.push(current.clone());
        let(tx,rx)=mpsc::channel();let service=Service{workers:HashMap::new(),results:tx.clone(),rx};
        tx.send((a,Ok(Snapshot::default()))).unwrap();tx.send((current,Err("current response".into()))).unwrap();
        let event=service.try_recv(&c).unwrap();assert_eq!(event.result.unwrap_err(),"current response");assert!(service.try_recv(&c).is_none());
    }

    #[test]
    fn claude_local_config_ignores_retired_reset_fields(){
        let current=json!({"enabled":true,"compact":false,"selected":"desktop","colors":{"desktop":"blue"},"accounts":[{"id":"desktop","provider":"Claude","alias":"离线账号","source":"fixture/config.json","slot":"first","enabled":true,"pinned":true}]});
        let mut legacy=current.clone();legacy["manual_resets"]=json!({"desktop":{"source":"fixture/config.json","slot":"first","five_hour":1000,"seven_day":2000}});
        let config=Config::from_json(&legacy);
        assert_eq!(config,Config::from_json(&current),"旧的手动时间不应影响账号及其他设置");
        assert!(config.json().get("manual_resets").is_none(),"保存配置不应继续保留已撤回的手动时间");
        assert_eq!(Config::from_json(&config.json()),config);
    }
    #[test]
    fn legacy_zcode_config_stays_editable_without_reading_login_or_refreshing(){
        let legacy=json!({"accounts":[{"id":"old","provider":"ZCode","alias":"个人","source":"synthetic/credentials.json","slot":"old-reference","enabled":true,"pinned":true}],"selected":"old","colors":{"old":"gold"}});
        let mut config=Config::from_json(&legacy);
        let original=config.clone();
        let account=&original.accounts[0];
        assert_eq!(Config::from_json(&config.json()),original);
        let cache=json!({"old":{"provider":"ZCode","slot":"old-reference","snapshot":Snapshot{at:1900000000,..Default::default()}}});
        assert!(account.cached_snapshot(&cache).is_none());
        let mut service=Service::start();
        assert!(service.refresh_with(original.accounts,|_,_|panic!("旧 ZCode 账号不应创建查询任务")));
        assert!(service.workers.is_empty());
        let agent=ureq::AgentBuilder::new().middleware(|_:ureq::Request,_:ureq::MiddlewareNext|panic!("旧 ZCode 账号不应发请求")).build();
        assert_eq!(fetch(&agent,&config.accounts[0]).unwrap_err().0,ZCODE_RECONNECT);
        assert_eq!(config.add(Provider::ZCode,String::new(),"synthetic/credentials.json".into()).unwrap_err(),ZCODE_RECONNECT);
        assert_eq!(config,Config::from_json(&legacy));
    }
    #[test]
    #[ignore="只读验证本机开启的 AI 账号"]
    fn enabled_account_probe(){
        let config=Config::load();
        let agent=http_agent();
        for a in config.accounts.iter().filter(|a|a.enabled){
            match fetch(&agent,a){
                Ok(s)=>println!("{} 查询成功，{} 个周期",a.provider.name(),s.windows.len()),
                Err((reason,_))=>println!("{} 查询失败：{}",a.provider.name(),reason),
            }
        }
    }
    #[test]
    fn native_discovery_keeps_distinct_accounts_and_does_not_change_their_files(){
        let dir=std::env::temp_dir().join(format!("daozai-discovery-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let personal=dir.join("personal.json");let work=dir.join("work.json");let duplicate=dir.join("duplicate.json");
        let a=r#"{"access_token":"synthetic-personal"}"#;let b=r#"{"access_token":"synthetic-work"}"#;
        fs::write(&personal,a).unwrap();fs::write(&work,b).unwrap();fs::write(&duplicate,a).unwrap();
        let mut config=Config::default();let paths=vec![(Provider::Kimi,personal.clone()),(Provider::Kimi,work.clone()),(Provider::Kimi,duplicate)];
        config.discover_files(&paths);
        assert_eq!(config.accounts.len(),2,"同一服务的不同有效账号都应被识别，相同账号只添加一次");
        config.accounts[0].enabled=false;config.accounts[0].alias="自定义备注".into();let saved=config.clone();
        config.discover_files(&paths);assert_eq!(config,saved,"重复识别不能覆盖原有账号偏好");
        assert_eq!(fs::read_to_string(personal).unwrap(),a);assert_eq!(fs::read_to_string(work).unwrap(),b);
        let _=fs::remove_dir_all(dir);
    }
    #[test]
    fn migrated_credentials_do_not_duplicate_accounts_or_merge_different_workspace_members(){
        let dir=std::env::temp_dir().join(format!("daozai-identity-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));fs::create_dir_all(&dir).unwrap();
        let token=|claims:Value|format!("e30.{}.synthetic",base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string()));
        let old=dir.join("old.json");let new=dir.join("new.json");
        fs::write(&old,json!({"access_token":token(json!({"user_id":"same-user","jti":"old"}))}).to_string()).unwrap();
        fs::File::options().write(true).open(&old).unwrap().set_times(fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH+Duration::from_secs(100))).unwrap();
        fs::write(&new,format!("\u{feff}{}",json!({"access_token":token(json!({"user_id":"same-user","jti":"new"}))}))).unwrap();
        let mut config=Config::default();config.add(Provider::Kimi,"保留备注".into(),old.clone()).unwrap();config.accounts[0].enabled=false;
        config.discover_files(&[(Provider::Kimi,old),(Provider::Kimi,new.clone())]);
        assert_eq!(config.accounts.len(),1);assert_eq!(config.accounts[0].alias,"保留备注");assert!(!config.accounts[0].enabled);assert_eq!(config.accounts[0].source,fs::canonicalize(&new).unwrap());
        for user in ["first-user","second-user"]{
            let path=dir.join(format!("{user}.json"));fs::write(&path,json!({"tokens":{"account_id":"same-workspace","access_token":token(json!({"sub":user}))}}).to_string()).unwrap();
            config.add(Provider::Codex,String::new(),path).unwrap();
        }
        assert_eq!(config.accounts.iter().filter(|a|a.provider==Provider::Codex).count(),2,"同一工作区的不同用户不能合并");
        let _=fs::remove_dir_all(dir);
    }
    #[test]
    #[ignore="按需只读核验本机识别与 Claude 本地额度，不保存配置或续期凭据"]
    fn native_account_read_only_probe(){
        let mut config=Config::load();let before=config.accounts.len();let report=config.discover();
        println!("discovery_added={} notes={:?}",report.added,report.notes);
        for provider in Provider::ALL{println!("provider={} accounts={}",provider.name(),config.accounts.iter().filter(|a|a.provider==provider).count());}
        let agent=http_agent();
        for account in config.accounts.iter().filter(|a|a.provider==Provider::Claude&&a.slot.is_some()){
            let snapshot=fetch(&agent,account).expect("Claude 桌面版本地额度应可只读获取");
            println!("claude_windows={:?}",snapshot.windows.iter().map(|w|(&w.label,w.remaining)).collect::<Vec<_>>());
        }
        for account in config.accounts.iter().skip(before){
            println!("discovered_account={}",json!({"id":account.id,"provider":account.provider.name(),"alias":account.alias,"source":account.source,"slot":account.slot,"enabled":account.enabled,"pinned":account.pinned}));
        }
        let saved=config.clone();assert_eq!(config.discover().added,0);assert_eq!(config,saved,"重复识别不能改变账号和偏好");
    }
    #[test] fn gemini_accounts_keep_colors_selection_and_credentials_separate(){
        let mut c=Config::default();let personal=c.connect_gemini("personal".into(),"个人".into());let work=c.connect_gemini("work".into(),"工作".into());c.colors.insert(personal.clone(),Accent::Cyan);c.colors.insert(work.clone(),Accent::Gold);c.accounts[0].pinned=false;
        c.connect_gemini("personal".into(),"个人更新".into());assert_eq!(c.accounts.len(),2);assert_eq!(c.selected,personal);assert!(!c.accounts[0].pinned);assert_eq!(c.colors[&work],Accent::Gold);assert_eq!(Config::from_json(&c.json()),c);let raw=c.json().to_string();assert!(!raw.contains("cookie"));assert!(!raw.contains("access_token"));assert!(c.add(Provider::Gemini,"错误来源".into(),"oauth_creds.json".into()).is_err());
    }
    #[test] fn grok_slots_share_a_file_but_keep_selection_colors_and_reconnection_separate(){
        let mut config=Config::from_json(&json!({"selected":"work","colors":{"personal":"green","work":"blue"},"accounts":[
            {"id":"personal","provider":"Grok Bot","alias":"个人","source":"sand-secrets.json","slot":"personal","pinned":true},
            {"id":"work","provider":"GrokBot","alias":"工作","source":"sand-secrets.json","slot":"work","pinned":false}
        ]}));
        assert_eq!(Config::from_json(&config.json()),config);let personal=config.accounts[0].clone();
        config.connect_grok("work".into(),"工作".into());
        assert_eq!(config.accounts.len(),2);assert_eq!(config.accounts[0],personal);assert_eq!(config.selected,"work");
        assert!(config.accounts[1].source.as_os_str().is_empty());assert!(!config.accounts[1].pinned);assert_eq!(config.colors["work"],Accent::Blue);
        let raw=config.json().to_string();assert!(!raw.contains("accessToken"));assert!(!raw.contains("refreshToken"));
    }
    #[test] fn old_or_unknown_colors_keep_accounts_and_use_brand_defaults(){
        let old=json!({"selected":"personal","accounts":[{"id":"personal","provider":"Codex","alias":"个人","source":"auth.json"}]});
        let old_config=Config::from_json(&old);assert_eq!(old_config.accounts.len(),1);assert!(old_config.colors.is_empty());
        for value in [json!("unknown"),json!(123),Value::Null]{let mut raw=old.clone();raw["colors"]=json!({"personal":value});let restored=Config::from_json(&raw);assert_eq!(restored.accounts,old_config.accounts);assert!(restored.colors.is_empty());}
    }
    #[test] fn colors_are_saved_per_account_without_changing_credentials_or_selection(){
        let mut c=Config::from_json(&json!({"selected":"personal","accounts":[{"id":"personal","provider":"Codex","alias":"个人","source":"personal/auth.json"},{"id":"work","provider":"Codex","alias":"工作","source":"work/auth.json"}]}));
        let accounts=c.accounts.clone();c.colors.insert("personal".into(),Accent::Violet);c.colors.insert("work".into(),Accent::Orange);
        let restored=Config::from_json(&c.json());assert_eq!(restored,c);assert_eq!(restored.accounts,accounts);assert_eq!(restored.selected,"personal");
        c.colors.remove("personal");let restored=Config::from_json(&c.json());assert!(!restored.colors.contains_key("personal"));assert_eq!(restored.colors["work"],Accent::Orange);
    }
    #[test] fn deepseek_reconnect_preserves_account_preferences(){
        let mut c=Config::default();let id=c.connect_deepseek("old".into(),"工作".into());c.accounts[0].pinned=false;c.accounts[0].enabled=false;c.colors.insert(id.clone(),Accent::Gold);
        assert_eq!(c.reconnect_deepseek(&id,"new".into(),"工作".into()).unwrap(),id);assert_eq!(c.accounts.len(),1);assert_eq!(c.accounts[0].slot.as_deref(),Some("new"));assert!(!c.accounts[0].pinned);assert!(!c.accounts[0].enabled);assert_eq!(c.colors[&id],Accent::Gold);
        c.connect_deepseek("other".into(),"个人".into());assert!(c.reconnect_deepseek(&id,"other".into(),"工作".into()).is_err());assert_eq!(c.accounts[0].slot.as_deref(),Some("new"));
    }
    #[test] fn deepseek_stays_last_and_visible_with_overflow(){
        let mut c=Config::default();c.connect_deepseek("key-reference".into(),"余额".into());
        for n in 0..5{c.accounts.push(Account{id:format!("c{n}"),provider:Provider::Codex,alias:String::new(),source:PathBuf::new(),slot:None,enabled:true,pinned:true});}
        assert_eq!(c.pinned_indices(),vec![1,2,3,4,5,0]);
        c.accounts[0].enabled=false;assert_eq!(c.pinned_indices(),vec![1,2,3,4,5]);
        assert!(!c.json().to_string().contains("api_key"));
    }
    #[test] fn codex_week_only_is_a_single_real_window(){let s=parse(Provider::Codex,&json!({"plan_type":"pro","rate_limit":{"primary_window":null,"secondary_window":{"used_percent":43,"limit_window_seconds":604800,"reset_at":1900000000}}})).unwrap();assert_eq!(s.rings().len(),1);assert_eq!(s.rings()[0].label,"本周");assert_eq!(s.rings()[0].remaining,57.0);}
    #[test] fn pro_plan_does_not_hide_an_existing_five_hour_window(){let s=parse(Provider::Codex,&json!({"plan_type":"pro","rate_limit":{"primary_window":{"used_percent":0,"limit_window_seconds":18000},"secondary_window":{"used_percent":25,"limit_window_seconds":604800}}})).unwrap();assert_eq!(s.rings().len(),2);assert_eq!(s.rings()[0].remaining,100.0);}
    #[test] fn primary_can_be_weekly_and_missing_is_not_unlimited(){let s=parse(Provider::Codex,&json!({"rate_limit":{"primary_window":{"used_percent":100,"limit_window_seconds":604800}}})).unwrap();assert_eq!(s.rings()[0].label,"本周");assert_eq!(s.rings()[0].remaining,0.0);assert!(parse(Provider::Codex,&json!({"rate_limit":{}})).is_err());assert!(parse(Provider::Codex,&json!({"rate_limit":{"primary_window":{"reset_at":1900000000}}})).is_err());}
    #[test] fn extra_codex_buckets_do_not_replace_main_windows(){let s=parse(Provider::Codex,&json!({"rate_limit":{"secondary_window":{"used_percent":20,"limit_window_seconds":604800}},"additional_rate_limits":[{"limit_name":"reserve","rate_limit":{"primary_window":{"used_percent":80,"limit_window_seconds":604800}}}]})).unwrap();assert_eq!(s.windows.len(),1);assert_eq!(s.extra[0].remaining,20.0);assert_eq!(s.windows[0].remaining,80.0);}
    #[test] fn kimi_current_usage_and_empty_account(){
        let s=parse(Provider::Kimi,&json!({"usages":{"limit_5h":{"used_ratio":"0.25"},"limit_month_code":{"used_ratio":0}}})).unwrap();
        assert_eq!(s.windows[0].remaining,75.0);assert_eq!(s.windows[1].remaining,100.0);
        assert!(parse(Provider::Kimi,&json!({})).unwrap_err().contains("已登录"));
    }
    #[test] fn claude_null_window_and_kimi_string_numbers(){let c=parse(Provider::Claude,&json!({"five_hour":null,"seven_day":{"utilization":60,"resets_at":"2030-01-01T12:00:00Z"}})).unwrap();assert_eq!(c.rings().len(),1);assert!(c.windows[0].reset.is_some());let k=parse(Provider::Kimi,&json!({"usage":{"limit":"100","remaining":"70"},"limits":[{"window":{"duration":300,"timeUnit":"TIME_UNIT_MINUTE"},"detail":{"limit":"20","used":"5"}}]})).unwrap();assert_eq!(k.rings().len(),2);assert_eq!(k.rings()[0].remaining,75.0);}
    #[test]
    fn relay_icon_preferences_are_per_account_and_compatible_with_old_config() {
        let legacy=json!({"accounts":[
            {"id":"a","provider":"New API","alias":"日常","source":"https://daily.example"},
            {"id":"b","provider":"New API","alias":"备用","source":"https://backup.example"},
            {"id":"c","provider":"Codex","alias":"本机","source":"auth.json"}
        ]});
        let mut config=Config::from_json(&legacy);
        let accounts=config.accounts.clone();
        assert!(accounts.iter().all(|account|config.relay_icon(account)==RelayIcon::Key));
        config.set_relay_icon(&accounts[0],RelayIcon::Plane);
        config.set_relay_icon(&accounts[1],RelayIcon::Arrows);
        config.set_relay_icon(&accounts[2],RelayIcon::Box);
        let mut saved=config.json();
        assert_eq!(Config::from_json(&saved),config);
        assert!(saved["relay_icons"]["c"].is_null());
        saved["relay_icons"]["b"]=json!("unknown");
        let mut restored=Config::from_json(&saved);
        assert_eq!(restored.relay_icon(&accounts[0]),RelayIcon::Plane);
        assert_eq!(restored.relay_icon(&accounts[1]),RelayIcon::Key);
        restored.set_relay_icon(&accounts[0],RelayIcon::Key);
        assert!(restored.relay_icons.is_empty());
    }

    #[test] fn multi_account_config_keeps_sources_and_selection_separate(){let mut c=Config::default();for n in 1..=2{c.accounts.push(Account{id:n.to_string(),provider:Provider::Codex,alias:format!("账号 {n}"),source:PathBuf::from(format!("profile-{n}/auth.json")),slot:None,enabled:true,pinned:true});}c.selected="2".into();let raw=c.json();assert_eq!(Config::from_json(&raw),c);assert_eq!(c.selected_index(),Some(1));assert_eq!(c.pinned_indices(),vec![0,1]);assert!(!raw.to_string().contains("access_token"));}
}
