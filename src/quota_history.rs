//! AI 额度的每日耗费统计。
//!
//! 各服务只返回「当前剩余」，没有历史接口，所以这里把每天第一次刷新成功的读数记作当天起点，
//! 当天耗费由当前读数减去当天起点得出；跨天后用新一天的起点结算前一天，历史跟着滚动。
//! 百分比型是百分点，数值型是金额或点数。只使用岛仔本机采样，不向任何服务端查询历史，也不回显凭据。
use super::{Account,Provider,Snapshot};
use chrono::{DateTime,Local,NaiveDate};
use std::collections::BTreeMap;
use std::path::Path;

/// 保留天数：够画近 30 天，也留出跨月对照。
pub(crate) const KEEP_DAYS:i64=90;
/// 展示的窗口天数。
pub(crate) const WINDOW_DAYS:i64=30;
/// 百分比窗口的满量程。
const FULL_PERCENT:f64=100.0;
/// 采样一次的最小变化，避免浮点噪声写成记录。
const EPSILON:f64=1e-9;
const VERSION:u32=1;

/// 一条可以记账的读数。`value` 越大表示用得越多（百分比型是已用百分点，数值型是已用金额或点数）。
struct Metric {key:String,value:f64,limit:Option<f64>,drain:bool}
impl Metric {
    /// 与当天起点相减得到当天耗费；读数回落视为周期重置，从当前读数起算。
    fn delta(&self,start:f64)->f64{
        let raw=if self.drain{(start-self.value).max(0.0)}
            else if self.value>=start{self.value-start}
            else{self.value};
        self.limit.map_or(raw,|limit|raw.min(limit.max(0.0)))
    }
}

#[derive(Clone,Debug,PartialEq,serde::Serialize,serde::Deserialize)]
pub(crate) struct History {
    #[serde(default)]version:u32,
    #[serde(default)]accounts:BTreeMap<String,Entry>,
}

#[derive(Clone,Debug,Default,PartialEq,serde::Serialize,serde::Deserialize)]
pub(crate) struct Entry {
    /// 仅用于排查历史文件里某个账号属于哪个服务，不参与计算。
    #[serde(default)]#[allow(dead_code)]provider:String,
    /// 指标 → 上次采样读数，用来算增量。
    #[serde(default)]marks:BTreeMap<String,Mark>,
    /// 本地日期（YYYY-MM-DD）→ 当天各指标的耗费。
    #[serde(default)]days:BTreeMap<String,Day>,
    /// 本地日期（YYYY-MM-DD）→ 当天第一次采样记下的原始读数。
    #[serde(default)]starts:BTreeMap<String,BTreeMap<String,f64>>,
}
#[derive(Clone,Copy,Debug,PartialEq,serde::Serialize,serde::Deserialize)]
struct Mark {at:i64,value:f64}
#[derive(Clone,Debug,Default,PartialEq,serde::Serialize,serde::Deserialize)]
struct Day {#[serde(default)]used:BTreeMap<String,f64>}

/// 一个账号近 30 天的汇总。单位跟着指标走：百分比型是「%」，余额类是货币符号。
#[derive(Clone,Debug,PartialEq)]
pub(crate) struct Summary {
    pub(crate) key:String,
    pub(crate) unit:String,
    pub(crate) today:f64,
    pub(crate) week:f64,
    pub(crate) month:f64,
    /// 近 30 天按日期升序，没有采样的天补 0，方便直接画柱状图。
    pub(crate) points:Vec<(String,f64)>,
}
impl Summary {
    pub(crate) fn peak(&self)->Option<(&str,f64)>{
        self.points.iter().fold(None,|best:Option<(&str,f64)>,(date,value)|match best{
            Some((_,peak)) if peak>=*value=>best,
            _ if *value>0.0=>Some((date.as_str(),*value)),
            _=>best,
        })
    }
    pub(crate) fn text(&self,value:f64)->String{text(value,&self.unit)}
    /// 常驻胶囊里的紧凑写法：省掉长单位，金额保留符号，量级大了取整。
    pub(crate) fn pill(&self,value:f64)->String{
        let short=|value:f64|if value>=100.0{format!("{value:.0}")}else if value>=10.0{format!("{value:.1}")}else{format!("{value:.2}")};
        match self.unit.as_str(){
            "%"=>format!("{value:.0}%"),
            "¥"|"$"=>format!("{}{}",self.unit,short(value)),
            "积分"|"点"=>short(value),
            other if other.len()==3=>format!("{:.2}",value),
            _=>short(value),
        }
    }
}

impl Default for History {
    fn default()->Self{Self{version:VERSION,accounts:BTreeMap::new()}}
}

impl History {
    pub(crate) fn load(path:&Path)->Self{
        let Ok(raw)=std::fs::read(path)else{return Self::default();};
        serde_json::from_slice::<Self>(raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw)).ok()
            .filter(|history|history.version==VERSION)
            .unwrap_or_default()
    }
    pub(crate) fn save(&self,path:&Path){
        if let Ok(raw)=serde_json::to_vec(self){let _=crate::model::atomic_write(path,&raw);}
    }

    /// 记一次采样。返回 true 表示有内容变化，调用方可以按刷新节奏落盘。
    pub(crate) fn record(&mut self,account:&Account,snapshot:&Snapshot,now:DateTime<Local>)->bool{
        let at=now.timestamp();
        let today=now.format("%Y-%m-%d").to_string();
        let metrics=metrics(snapshot);
        if metrics.is_empty(){return false;}
        let entry=self.accounts.entry(account.id.clone()).or_default();
        entry.provider=account.provider.name().to_owned();
        let readings:BTreeMap<String,f64>=metrics.iter().map(|metric|(metric.key.clone(),metric.value)).collect();
        if !entry.starts.contains_key(&today){
            // 跨天后的第一次采样：先用新一天的起点结算昨天，再记下今天的起点。
            let yesterday=(now.date_naive()-chrono::Duration::days(1)).format("%Y-%m-%d").to_string();
            if let Some(start)=entry.starts.get(&yesterday).cloned(){
                entry.write_day(&yesterday,&start,&metrics);
            }
            entry.starts.insert(today.clone(),readings);
            // 旧算法在当天留下的累计值不再沿用，当天从新起点重新计算。
            entry.days.remove(&today);
        }else if let Some(start)=entry.starts.get_mut(&today){
            // 当天新出现的指标以当前读数为起点，避免第一次看到就记成整天消耗。
            for (key,value) in &readings{start.entry(key.clone()).or_insert(*value);}
        }
        let start=entry.starts.get(&today).cloned().unwrap_or_default();
        entry.write_day(&today,&start,&metrics);
        for metric in metrics{entry.marks.insert(metric.key.clone(),Mark{at,value:metric.value});}
        entry.prune(now.date_naive());
        true
    }

    /// 用 Claude 桌面版自带的用量历史回填，仅补没有实测记录的日子，避免与采样重复计数。
    pub(crate) fn backfill_claude(&mut self,account:&Account,now:DateTime<Local>)->bool{
        if account.provider!=Provider::Claude{return false;}
        let Ok(rows)=super::claude::weekly_history(&account.source,account,now.timestamp())else{return false;};
        if rows.is_empty(){return false;}
        let entry=self.accounts.entry(account.id.clone()).or_default();
        entry.provider=account.provider.name().to_owned();
        let mut changed=false;
        for (date,value) in rows{
            let key=weekly_key();
            if entry.starts.contains_key(&date)||entry.days.get(&date).is_some_and(|day|day.used.contains_key(&key)){continue;}
            if value<=EPSILON{continue;}
            *entry.days.entry(date).or_default().used.entry(key).or_insert(0.0)+=value;
            changed=true;
        }
        entry.prune(now.date_naive());
        changed
    }

    pub(crate) fn summary(&self,id:&str,today:NaiveDate)->Option<Summary>{
        let entry=self.accounts.get(id)?;
        let key=primary(entry)?;
        if !entry.days.values().any(|day|day.used.contains_key(&key)){return None;}
        let points:Vec<(String,f64)>=(0..WINDOW_DAYS).rev().map(|offset|{
            let date=(today-chrono::Duration::days(offset)).format("%Y-%m-%d").to_string();
            let value=entry.days.get(&date).and_then(|day|day.used.get(&key)).copied().unwrap_or(0.0);
            (date,value)
        }).collect();
        let today_value=points.last().map(|(_,value)|*value).unwrap_or(0.0);
        let week=points.iter().rev().take(7).map(|(_,value)|*value).sum();
        let month=points.iter().map(|(_,value)|*value).sum();
        Some(Summary{key:key.clone(),unit:unit_of(&key).to_owned(),today:today_value,week,month,points})
    }

    /// 账号停用或移除后清掉它的历史，避免同一个 id 复用时串账。
    pub(crate) fn forget(&mut self,id:&str)->bool{self.accounts.remove(id).is_some()}
}

impl Entry {
    /// 把某天各指标的耗费写成「当前读数与那天起点之差」，同一天重复写入时覆盖而不是累加。
    fn write_day(&mut self,date:&str,start:&BTreeMap<String,f64>,metrics:&[Metric]){
        for metric in metrics{
            let Some(&start)=start.get(&metric.key)else{continue;};
            let delta=metric.delta(start);
            if delta>EPSILON{
                *self.days.entry(date.to_owned()).or_default().used.entry(metric.key.clone()).or_insert(0.0)=delta;
            }else if let Some(day)=self.days.get_mut(date){
                day.used.remove(&metric.key);
                if day.used.is_empty(){self.days.remove(date);}
            }
        }
    }
    fn prune(&mut self,today:NaiveDate){
        let oldest=(today-chrono::Duration::days(KEEP_DAYS)).format("%Y-%m-%d").to_string();
        self.days.retain(|date,_|*date>=oldest);
        self.starts.retain(|date,_|*date>=oldest);
    }
}

/// 指标键始终以 `|<单位>` 结尾，便于直接取单位显示。
fn unit_of(key:&str)->&str{key.rsplit('|').next().unwrap_or("%")}
/// Claude 桌面版历史回填到的主指标：周额度。
fn weekly_key()->String{"p|本周|604800|%".to_owned()}

/// 一个账号的「主指标」：能算钱的优先，其次点数，最后取周期最长的百分比窗口。
fn primary(entry:&Entry)->Option<String>{
    let kind=|key:&str|key.split('|').next().unwrap_or_default().to_owned();
    for wanted in ["b","c","r","n"]{
        if let Some(key)=entry.marks.keys().find(|key|kind(key)==wanted){return Some(key.clone());}
    }
    entry.marks.keys().filter(|key|kind(key)=="p")
        .max_by_key(|key|seconds_of(key))
        .cloned()
}
/// 百分比窗口的周期长度；没有声明周期（如「本月总额度」）视作最长，优先作为主指标。
fn seconds_of(key:&str)->i64{key.split('|').nth(2).and_then(|s|s.parse().ok()).unwrap_or(i64::MAX)}

/// 把快照折算成可记账的读数。
fn metrics(snapshot:&Snapshot)->Vec<Metric>{
    let mut out=Vec::new();
    if let Some(wallet)=&snapshot.wallet{
        for balance in &wallet.balances{
            out.push(Metric{key:format!("b|{}|{}",balance.currency,balance.symbol()),value:balance.total,limit:None,drain:true});
        }
    }
    if let Some(credits)=&snapshot.credits{
        out.push(Metric{key:"c|积分|积分".into(),value:credits.remaining,limit:None,drain:true});
    }
    if let Some(relay)=&snapshot.relay{
        for amount in relay.amounts.iter().filter(|amount|amount.displayable()&&!amount.unlimited){
            let value=amount.used.or_else(||amount.limit.zip(amount.remaining).map(|(limit,remaining)|limit-remaining));
            let Some(value)=value.filter(|value|value.is_finite()&&*value>=0.0)else{continue};
            out.push(Metric{key:format!("r|{}|{}",amount.label,amount.unit),value,limit:amount.limit,drain:false});
        }
    }
    for window in snapshot.windows.iter().chain(snapshot.extra.iter()){
        if let Some(amount)=&window.amount{
            if !(amount.limit>0.0&&amount.remaining.is_finite()){continue;}
            out.push(Metric{key:format!("n|{}|点",window.label),value:(amount.limit-amount.remaining).max(0.0),limit:Some(amount.limit),drain:false});
        }else if window.remaining.is_finite(){
            let seconds=window.seconds.map(|s|s.to_string()).unwrap_or_default();
            out.push(Metric{key:format!("p|{}|{}|%",window.label,seconds),value:(FULL_PERCENT-window.remaining as f64).clamp(0.0,FULL_PERCENT),limit:Some(FULL_PERCENT),drain:false});
        }
    }
    out
}

/// 耗费的统一写法。百分比留一位小数，金额保留两位，点数按量级取整。
pub(crate) fn text(value:f64,unit:&str)->String{
    if value<=0.0&&unit=="%"{return "0%".into();}
    match unit{
        "%"=>if value>0.0&&value<0.1{"<0.1%".into()}else{format!("{value:.1}%")},
        "积分"=>format!("{value:.0} 积分"),
        "点"=>if value>=100.0{format!("{value:.0} 点")}else{format!("{value:.1} 点")},
        "¥"|"$"=>format!("{unit}{value:.2}"),
        other if other.len()==3&&other.chars().all(|c|c.is_ascii_uppercase())=>format!("{value:.2} {other}"),
        other=>format!("{value:.2}{other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quota::{Amount,Window};
    use chrono::TimeZone;

    fn account(provider:Provider)->Account{
        Account{id:"acc-1".into(),provider,alias:"测试".into(),source:"fixture.json".into(),slot:None,enabled:true,pinned:false}
    }
    fn percent_snapshot(at:i64,remaining:f32)->Snapshot{
        Snapshot{at,windows:vec![Window{label:"本周".into(),seconds:Some(604800),remaining,reset:None,amount:None}],..Default::default()}
    }
    fn at(day:u32,hour:u32,minute:u32)->DateTime<Local>{
        Local.with_ymd_and_hms(2026,12,day,hour,minute,0).unwrap()
    }
    fn used(history:&History,id:&str,date:&str,key:&str)->f64{
        history.accounts[id].days.get(date).and_then(|day|day.used.get(key)).copied().unwrap_or(0.0)
    }

    #[test]
    fn daily_usage_is_the_difference_from_the_first_sample_of_the_day(){
        let mut history=History::default();let account=account(Provider::Codex);
        assert!(history.record(&account,&percent_snapshot(1,90.0),at(10,9,0)),"当天首次采样写入起点");
        assert_eq!(used(&history,"acc-1","2026-12-10","p|本周|604800|%"),0.0,"起点本身不算耗费");
        assert!(history.record(&account,&percent_snapshot(2,84.0),at(10,9,3)));
        assert!(history.record(&account,&percent_snapshot(3,80.0),at(10,9,6)));
        assert!((used(&history,"acc-1","2026-12-10","p|本周|604800|%")-10.0).abs()<1e-6);
    }

    #[test]
    fn a_reset_restarts_the_count_instead_of_going_negative(){
        let mut history=History::default();let account=account(Provider::Codex);
        history.record(&account,&percent_snapshot(1,20.0),at(10,9,0));
        history.record(&account,&percent_snapshot(2,10.0),at(10,9,3));
        // 周期重置：剩余回到 95%（本期已用 5%），再从 95% 掉到 60%。
        history.record(&account,&percent_snapshot(3,95.0),at(10,12,0));
        assert!((used(&history,"acc-1","2026-12-10","p|本周|604800|%")-5.0).abs()<1e-6,"重置后从当前读数算起");
        history.record(&account,&percent_snapshot(4,60.0),at(10,12,3));
        assert!((used(&history,"acc-1","2026-12-10","p|本周|604800|%")-40.0).abs()<1e-6,"从归零后的起点算到当前");
    }

    #[test]
    fn balance_counts_spending_and_ignores_recharges(){
        use crate::quota::deepseek::{Balance,Wallet};
        let wallet=|total:f64|Snapshot{at:1,wallet:Some(Wallet{available:true,balances:vec![Balance{currency:"CNY".into(),total,granted:0.0,topped_up:total}]}),..Default::default()};
        let mut history=History::default();let account=account(Provider::DeepSeek);
        history.record(&account,&wallet(50.0),at(10,9,0));
        history.record(&account,&wallet(46.5),at(10,9,3));
        assert!((used(&history,"acc-1","2026-12-10","b|CNY|¥")-3.5).abs()<1e-6);
        // 充值：当前余额高于当天起点，不记成负数或抵消已有花费。
        history.record(&account,&wallet(100.0),at(10,10,0));
        assert_eq!(used(&history,"acc-1","2026-12-10","b|CNY|¥"),0.0);
    }

    #[test]
    fn the_first_sample_of_a_new_day_starts_a_fresh_baseline(){
        use crate::quota::deepseek::{Balance,Wallet};
        let wallet=|total:f64|Snapshot{at:1,wallet:Some(Wallet{available:true,balances:vec![Balance{currency:"CNY".into(),total,granted:0.0,topped_up:total}]}),..Default::default()};
        let mut history=History::default();let account=account(Provider::DeepSeek);
        history.record(&account,&wallet(50.0),at(5,9,0));
        // 关机三天后开机：当天首次读数作为当天起点，不把多日差额堆到当天。
        history.record(&account,&wallet(20.0),at(8,9,0));
        assert_eq!(used(&history,"acc-1","2026-12-08","b|CNY|¥"),0.0);
        history.record(&account,&wallet(18.0),at(8,9,3));
        assert!((used(&history,"acc-1","2026-12-08","b|CNY|¥")-2.0).abs()<1e-6);
    }

    #[test]
    fn the_day_turns_over_at_local_midnight(){
        let mut history=History::default();let account=account(Provider::Codex);
        history.record(&account,&percent_snapshot(1,80.0),at(10,23,50));
        history.record(&account,&percent_snapshot(2,70.0),at(10,23,55));
        assert!((used(&history,"acc-1","2026-12-10","p|本周|604800|%")-10.0).abs()<1e-6);
        // 零点后的第一次采样是 11 日的起点，也顺手结算 10 日：10 日起点已用 20%，此刻已用 32%。
        history.record(&account,&percent_snapshot(3,68.0),at(11,0,5));
        assert_eq!(used(&history,"acc-1","2026-12-11","p|本周|604800|%"),0.0);
        assert!((used(&history,"acc-1","2026-12-10","p|本周|604800|%")-12.0).abs()<1e-6);
        history.record(&account,&percent_snapshot(4,60.0),at(11,0,10));
        assert!((used(&history,"acc-1","2026-12-11","p|本周|604800|%")-8.0).abs()<1e-6);
    }

    #[test]
    fn a_day_with_a_single_sample_is_settled_by_the_next_days_first_sample(){
        let mut history=History::default();let account=account(Provider::Codex);
        // 10 日只采样了一次，耗费无法当天算出；11 日第一次采样用两天起点之差补上。
        history.record(&account,&percent_snapshot(1,90.0),at(10,9,0));
        history.record(&account,&percent_snapshot(2,70.0),at(11,9,0));
        assert!((used(&history,"acc-1","2026-12-10","p|本周|604800|%")-20.0).abs()<1e-6);
        assert_eq!(used(&history,"acc-1","2026-12-11","p|本周|604800|%"),0.0);
        // 断开一天没采样时，差值无法归属，不把多日消耗堆到有记录的那天。
        history.record(&account,&percent_snapshot(3,50.0),at(13,9,0));
        assert_eq!(used(&history,"acc-1","2026-12-12","p|本周|604800|%"),0.0);
        assert_eq!(used(&history,"acc-1","2026-12-11","p|本周|604800|%"),0.0);
    }

    #[test]
    fn points_and_relay_usage_use_their_own_units(){
        let mut history=History::default();let kiro=account(Provider::Kiro);
        let points=|remaining:f64|Snapshot{at:1,windows:vec![Window{label:"月度额度".into(),seconds:None,remaining:50.0,reset:None,amount:Some(Amount::new(remaining,1000.0))}],..Default::default()};
        history.record(&kiro,&points(1000.0),at(10,9,0));
        history.record(&kiro,&points(880.0),at(10,9,3));
        let summary=history.summary("acc-1",NaiveDate::from_ymd_opt(2026,12,10).unwrap()).unwrap();
        assert_eq!(summary.key,"n|月度额度|点");
        assert_eq!(summary.text(summary.today),"120 点");

        use crate::quota::relay::{Amount as RelayAmount,Quota,Scope};
        let mut history=History::default();let relay=account(Provider::NewApi);
        let quota=|used:f64|Snapshot{at:1,relay:Some(Quota{source:"https://site".into(),amounts:vec![RelayAmount{scope:Scope::Account,label:"账户余额".into(),unit:"USD".into(),remaining:Some(100.0-used),limit:Some(100.0),used:Some(used),unlimited:false}],expires_at:None}),..Default::default()};
        history.record(&relay,&quota(10.0),at(10,9,0));
        history.record(&relay,&quota(12.5),at(10,9,3));
        assert!((used(&history,"acc-1","2026-12-10","r|账户余额|USD")-2.5).abs()<1e-6);
    }

    #[test]
    fn weekly_window_is_the_primary_series_over_the_five_hour_one(){
        let mut history=History::default();let account=account(Provider::Claude);
        let snapshot=|five_hour:f32,weekly:f32|Snapshot{at:1,windows:vec![
            Window{label:"5 小时".into(),seconds:Some(18000),remaining:five_hour,reset:None,amount:None},
            Window{label:"本周".into(),seconds:Some(604800),remaining:weekly,reset:None,amount:None},
        ],..Default::default()};
        history.record(&account,&snapshot(20.0,80.0),at(10,9,0));
        history.record(&account,&snapshot(10.0,70.0),at(10,9,3));
        let summary=history.summary("acc-1",NaiveDate::from_ymd_opt(2026,12,10).unwrap()).unwrap();
        assert_eq!(summary.key,"p|本周|604800|%");
        assert_eq!(summary.today,10.0,"主序列只统计周窗口的消耗");
    }

    #[test]
    fn the_thirty_day_window_pads_missing_days_with_zero(){
        let mut history=History::default();let account=account(Provider::Codex);
        history.record(&account,&percent_snapshot(1,90.0),at(10,9,0));
        history.record(&account,&percent_snapshot(2,80.0),at(10,9,3));
        let summary=history.summary("acc-1",NaiveDate::from_ymd_opt(2026,12,12).unwrap()).unwrap();
        assert_eq!(summary.points.len(),WINDOW_DAYS as usize);
        assert_eq!(summary.points[0].0,"2026-11-13");
        assert_eq!(summary.points.last().unwrap(),&("2026-12-12".to_string(),0.0));
        assert!((summary.month-10.0).abs()<1e-6);
        assert_eq!(summary.peak().map(|(date,_)|date),Some("2026-12-10"));
    }

    #[test]
    fn a_state_without_samples_reports_no_series(){
        let history=History::default();
        assert!(history.summary("acc-1",NaiveDate::from_ymd_opt(2026,12,10).unwrap()).is_none());
    }

    #[test]
    fn history_survives_a_round_trip_and_drops_old_days(){
        let dir=std::env::temp_dir().join(format!("daozai-usage-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();let path=dir.join("ai-quota-history.json");
        let mut history=History::default();let account=account(Provider::Codex);
        history.record(&account,&percent_snapshot(1,90.0),at(10,9,0));
        history.record(&account,&percent_snapshot(2,80.0),at(10,9,3));
        // 很旧的一天会被裁剪掉，不会一直留在文件里。
        history.accounts.get_mut("acc-1").unwrap().days.insert("2025-01-01".into(),Day{used:BTreeMap::from([("p|本周|604800|%".to_string(),12.0)])});
        history.save(&path);
        let restored=History::load(&path);
        assert_eq!(restored,history,"保存后应能原样读回");
        let mut trimmed=history.clone();trimmed.record(&account,&percent_snapshot(3,79.0),at(10,9,6));
        assert!(!trimmed.accounts["acc-1"].days.contains_key("2025-01-01"),"超过保留期的日期要在记账时清理");
        assert!(History::load(&dir.join("missing.json")).accounts.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn removed_accounts_do_not_keep_their_ledger(){
        let mut history=History::default();let account=account(Provider::Codex);
        history.record(&account,&percent_snapshot(1,90.0),at(10,9,0));
        history.record(&account,&percent_snapshot(2,80.0),at(10,9,3));
        assert!(history.forget("acc-1"));
        assert!(history.summary("acc-1",NaiveDate::from_ymd_opt(2026,12,10).unwrap()).is_none());
    }

    #[test]
    fn numbers_read_the_way_the_card_shows_them(){
        assert_eq!(text(12.34,"%"),"12.3%");
        assert_eq!(text(0.0,"%"),"0%");
        assert_eq!(text(3.5,"¥"),"¥3.50");
        assert_eq!(text(2.5,"USD"),"2.50 USD");
        assert_eq!(text(1234.0,"点"),"1234 点");
        assert_eq!(text(12.25,"点"),"12.2 点");
        assert_eq!(text(840.0,"积分"),"840 积分");
    }

    #[test]
    fn claude_desktop_history_backfills_only_days_without_samples(){
        use std::fs;
        let dir=std::env::temp_dir().join(format!("daozai-usage-claude-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let config=dir.join("config.json");let identity=serde_json::json!({"lastKnownAccountUuid":"owner","oauth:tokenCacheV2":"unreadable"}).to_string();fs::write(&config,&identity).unwrap();
        let now=Local.with_ymd_and_hms(2026,12,10,10,0,0).unwrap();
        let stamp=|day:u32,hour:u32|Local.with_ymd_and_hms(2026,12,day,hour,0,0).unwrap().timestamp_millis();
        let history=serde_json::json!({"version":2,"samples":[
            {"t":stamp(8,9),"org":"org-1","u":{"fh":10,"sd":40}},
            {"t":stamp(8,11),"org":"org-1","u":{"fh":20,"sd":46}},
            {"t":stamp(9,9),"org":"org-1","u":{"fh":10,"sd":46}},
            {"t":stamp(9,11),"org":"org-1","u":{"fh":15,"sd":52}},
            {"t":stamp(10,9),"org":"other-org","u":{"fh":5,"sd":99}}
        ]}).to_string();
        fs::write(dir.join("plan-usage-history.json"),&history).unwrap();
        let account=Account{id:"claude-1".into(),provider:Provider::Claude,alias:"Claude".into(),source:config.clone(),slot:Some(super::super::claude::account_slot("owner","org-1")),enabled:true,pinned:true};
        let mut ledger=History::default();
        assert!(ledger.backfill_claude(&account,now));
        assert!((used(&ledger,"claude-1","2026-12-08",&weekly_key())-6.0).abs()<1e-6);
        assert!((used(&ledger,"claude-1","2026-12-09",&weekly_key())-6.0).abs()<1e-6);
        assert_eq!(used(&ledger,"claude-1","2026-12-10",&weekly_key()),0.0,"别的组织的记录不能串到本账号");
        // 已经有实测记录的日子不被回填覆盖，也不会相加。
        ledger.accounts.get_mut("claude-1").unwrap().days.entry("2026-12-09".into()).or_default().used.insert(weekly_key(),3.0);
        ledger.backfill_claude(&account,now);
        assert!((used(&ledger,"claude-1","2026-12-09",&weekly_key())-3.0).abs()<1e-6);
        fs::remove_dir_all(&dir).unwrap();
    }
}
