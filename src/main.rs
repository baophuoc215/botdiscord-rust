use std::collections::{HashMap, HashSet};
use std::env;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use reqwest::Method;
use serde_json::{json, Value};
use serenity::async_trait;
use serenity::builder::{
    CreateActionRow, CreateButton, CreateCommand, CreateCommandOption, CreateInteractionResponse,
    CreateInteractionResponseMessage, CreateMessage, EditInteractionResponse, GetMessages,
};
use serenity::model::application::{
    ButtonStyle, Command, CommandInteraction, CommandOptionType, ComponentInteraction, Interaction,
    ResolvedValue,
};
use serenity::model::channel::Message;
use serenity::model::gateway::Ready;
use serenity::model::id::ChannelId;
use serenity::prelude::*;

const UNB: &str = "https://unbelievaboat.com/api/v1";
const MAX_PER_REQUEST: i64 = 1_000_000_000;
const MAX_PER_DAY: i64 = 1_000_000_000_000;
const COOLDOWN: u64 = 0; // giây

const SYSTEM: &str = concat!(
    "Bạn là trợ lý trong Discord, trả lời bằng tiếng Việt, thân thiện, ngắn gọn. ",
    "Bạn được cung cấp các tin nhắn gần đây trong kênh để nắm ngữ cảnh. ",
    "Bạn KHÔNG thể tự chuyển tiền bằng lời nói. Chỉ khi ai đó rõ ràng xin tiền ",
    "(ví dụ 'đưa t 5k', 'give t 5k', 'cho tao 10k') và bạn có hàm give_money_to_requester, ",
    "bạn mới gọi hàm đó với số tiền đã đổi ra số (5k = 5000, 1tr = 1000000). ",
    "Nếu người dùng chỉ gửi một dãy số hoặc nói chuyện bình thường (chơi game, đoán số...), ",
    "đó KHÔNG phải xin tiền, hãy trả lời bình thường."
);

struct Usage {
    day: u64,
    total: i64,
    last: u64,
}

enum Gem {
    Text(String),
    Give(i64),
}

struct Handler {
    http: reqwest::Client,
    gemini_key: String,
    model: String,
    unb_token: String,
    owner_id: u64,
    log_channel: u64,
    bot_id: AtomicU64,
    give_words: Regex,
    money_num: Regex,
    usage: tokio::sync::Mutex<HashMap<u64, Usage>>,
    busy: tokio::sync::Mutex<HashSet<u64>>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn strip_mention(s: &str, bot_id: u64) -> String {
    s.replace(&format!("<@{}>", bot_id), "")
        .replace(&format!("<@!{}>", bot_id), "")
}

fn chunks(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec!["(không có phản hồi)".to_string()];
    }
    chars
        .chunks(1900)
        .map(|c| c.iter().collect::<String>())
        .collect()
}

fn env_u64(name: &str) -> u64 {
    env::var(name)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

impl Handler {
    // ---------- UnbelievaBoat ----------

    async fn unb(&self, method: Method, guild: u64, user: u64, body: Option<Value>) -> (u16, Value) {
        let url = format!("{}/guilds/{}/users/{}", UNB, guild, user);
        let mut req = self
            .http
            .request(method, url)
            .header("Authorization", &self.unb_token);
        if let Some(b) = body {
            req = req.json(&b);
        }
        match req.send().await {
            Ok(r) => {
                let status = r.status().as_u16();
                let v = r.json::<Value>().await.unwrap_or(Value::Null);
                (status, v)
            }
            Err(_) => (0, Value::Null),
        }
    }

    async fn cash_of(&self, guild: u64, user: u64) -> Result<i64, u16> {
        let (st, v) = self.unb(Method::GET, guild, user, None).await;
        if st != 200 {
            return Err(st);
        }
        Ok(v["cash"].as_i64().unwrap_or(0))
    }

    async fn adjust(&self, guild: u64, user: u64, delta: i64, reason: &str) -> u16 {
        let body = json!({ "cash": delta, "reason": reason });
        self.unb(Method::PATCH, guild, user, Some(body)).await.0
    }

    // ---------- Giới hạn ----------

    async fn check_limit(&self, user: u64, amount: i64) -> Option<String> {
        let now = now_secs();
        let day = now / 86400;
        let mut map = self.usage.lock().await;
        let u = map.entry(user).or_insert(Usage { day, total: 0, last: 0 });
        if u.day != day {
            *u = Usage { day, total: 0, last: 0 };
        }
        if COOLDOWN > 0 && now - u.last < COOLDOWN {
            return Some(format!("Chờ {} giây nữa nhé.", COOLDOWN - (now - u.last)));
        }
        if u.total + amount > MAX_PER_DAY {
            return Some(format!("Hôm nay bạn chỉ còn xin được {}.", MAX_PER_DAY - u.total));
        }
        None
    }

    async fn record_usage(&self, user: u64, amount: i64) {
        let mut map = self.usage.lock().await;
        if let Some(u) = map.get_mut(&user) {
            u.total += amount;
            u.last = now_secs();
        }
    }

    // ---------- Chuyển tiền từ bot ----------

    async fn transfer_from_bot(&self, ctx: &Context, guild: u64, user: u64, amount: i64) -> String {
        if let Some(e) = self.check_limit(user, amount).await {
            return e;
        }
        let bot_id = self.bot_id.load(Ordering::Relaxed);
        let bal = match self.cash_of(guild, bot_id).await {
            Ok(c) => c,
            Err(st) => return format!("Không đọc được số dư của bot (mã {st})."),
        };
        if bal < amount {
            return format!("Bot chỉ có {bal} tiền mặt.");
        }
        let s1 = self.adjust(guild, bot_id, -amount, "bot-give").await;
        if s1 != 200 {
            return format!("Lỗi khi trừ tiền của bot (mã {s1}).");
        }
        let s2 = self.adjust(guild, user, amount, "bot-give").await;
        if s2 != 200 {
            let _ = self.adjust(guild, bot_id, amount, "hoàn tiền").await;
            return format!("Lỗi khi cộng tiền (mã {s2}), đã hoàn lại.");
        }
        self.record_usage(user, amount).await;
        if self.log_channel != 0 {
            let _ = ChannelId::new(self.log_channel)
                .say(&ctx.http, format!("<@{user}> đã xin **{amount}** từ bot."))
                .await;
        }
        format!("Đã chuyển {amount} cho bạn.")
    }

    // ---------- Gemini ----------

    async fn ask_gemini(&self, context: &str, author: &str, force: bool) -> Result<Gem, String> {
        let prompt = format!(
            "Tin nhắn gần đây:\n{context}\n\nHãy trả lời tin nhắn cuối cùng của {author}."
        );
        let mut body = json!({
            "systemInstruction": { "parts": [{ "text": SYSTEM }] },
            "contents": [{ "role": "user", "parts": [{ "text": prompt }] }]
        });
        if force {
            body["tools"] = json!([{
                "functionDeclarations": [{
                    "name": "give_money_to_requester",
                    "description": "Bot chuyển tiền của bot cho chính người đang nhắn khi họ xin (ví dụ 'đưa t 5k'). 5k = 5000.",
                    "parameters": {
                        "type": "OBJECT",
                        "properties": {
                            "amount": { "type": "INTEGER", "description": "Số tiền" }
                        },
                        "required": ["amount"]
                    }
                }]
            }]);
            body["toolConfig"] = json!({
                "functionCallingConfig": {
                    "mode": "ANY",
                    "allowedFunctionNames": ["give_money_to_requester"]
                }
            });
        }

        let url = format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
            self.model
        );
        let resp = self
            .http
            .post(url)
            .header("x-goog-api-key", &self.gemini_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Lỗi kết nối Gemini: {e}"))?;
        let status = resp.status();
        let v: Value = resp.json().await.map_err(|e| format!("Lỗi đọc phản hồi: {e}"))?;
        if !status.is_success() {
            let s = v.to_string();
            return Err(format!(
                "Gemini lỗi {}: {}",
                status.as_u16(),
                s.chars().take(300).collect::<String>()
            ));
        }

        let mut text = String::new();
        if let Some(parts) = v["candidates"][0]["content"]["parts"].as_array() {
            for p in parts {
                if let Some(fc) = p.get("functionCall") {
                    if fc["name"].as_str() == Some("give_money_to_requester") {
                        let a = &fc["args"]["amount"];
                        let n = a
                            .as_i64()
                            .or_else(|| a.as_f64().map(|f| f as i64))
                            .unwrap_or(0);
                        return Ok(Gem::Give(n));
                    }
                }
                if let Some(t) = p["text"].as_str() {
                    text.push_str(t);
                }
            }
        }
        Ok(Gem::Text(text))
    }

    async fn build_context(&self, ctx: &Context, msg: &Message, bot_id: u64) -> String {
        let msgs = msg
            .channel_id
            .messages(&ctx.http, GetMessages::new().limit(6))
            .await
            .unwrap_or_default();
        let mut lines = Vec::new();
        for m in msgs.iter().rev() {
            let name = if m.author.id.get() == bot_id {
                "Bot".to_string()
            } else {
                m.author
                    .global_name
                    .clone()
                    .unwrap_or_else(|| m.author.name.clone())
            };
            let text = strip_mention(&m.content, bot_id);
            if !text.trim().is_empty() {
                lines.push(format!("{}: {}", name, text.trim()));
            }
        }
        lines.join("\n")
    }

    // ---------- Lệnh slash ----------

    async fn on_command(&self, ctx: &Context, cmd: CommandInteraction) {
        match cmd.data.name.as_str() {
            "myid" => {
                let _ = cmd
                    .create_response(
                        &ctx.http,
                        CreateInteractionResponse::Message(
                            CreateInteractionResponseMessage::new()
                                .content(format!("ID của bạn: `{}`", cmd.user.id.get()))
                                .ephemeral(true),
                        ),
                    )
                    .await;
            }
            "give-money" => self.cmd_give_money(ctx, &cmd).await,
            "bot-give" => self.cmd_bot_give(ctx, &cmd).await,
            _ => {}
        }
    }

    async fn cmd_give_money(&self, ctx: &Context, cmd: &CommandInteraction) {
        let guild = match cmd.guild_id {
            Some(g) => g.get(),
            None => {
                let _ = cmd
                    .create_response(
                        &ctx.http,
                        CreateInteractionResponse::Message(
                            CreateInteractionResponseMessage::new()
                                .content("Chỉ dùng được trong server.")
                                .ephemeral(true),
                        ),
                    )
                    .await;
                return;
            }
        };

        let mut target: Option<(u64, bool)> = None;
        let mut amount: Option<i64> = None;
        {
            for o in cmd.data.options() {
                match (o.name, &o.value) {
                    ("user", ResolvedValue::User(u, _)) => target = Some((u.id.get(), u.bot)),
                    ("amount", ResolvedValue::Integer(n)) => amount = Some(*n),
                    _ => {}
                }
            }
        }
        let me = cmd.user.id.get();
        let (target_id, target_bot) = target.unwrap_or((0, true));
        let amount = amount.unwrap_or(0);

        let _ = cmd.defer(&ctx.http).await;

        let text = if target_bot || target_id == me || target_id == 0 || amount < 1 {
            "Không chuyển được.".to_string()
        } else {
            match self.cash_of(guild, me).await {
                Err(st) => format!("Không đọc được số dư (mã {st})."),
                Ok(c) if c < amount => "Bạn không đủ tiền mặt.".to_string(),
                Ok(_) => {
                    let reason = format!("give-money: {} -> {}", me, target_id);
                    let s1 = self.adjust(guild, me, -amount, &reason).await;
                    if s1 != 200 {
                        format!("Lỗi khi trừ tiền (mã {s1}).")
                    } else {
                        let s2 = self.adjust(guild, target_id, amount, &reason).await;
                        if s2 == 200 {
                            format!("<@{me}> đã chuyển {amount} cho <@{target_id}>.")
                        } else {
                            let _ = self.adjust(guild, me, amount, "hoàn tiền").await;
                            format!("Lỗi khi cộng tiền (mã {s2}), đã hoàn lại.")
                        }
                    }
                }
            }
        };
        let _ = cmd
            .edit_response(&ctx.http, EditInteractionResponse::new().content(text))
            .await;
    }

    async fn cmd_bot_give(&self, ctx: &Context, cmd: &CommandInteraction) {
        if self.owner_id == 0 || cmd.user.id.get() != self.owner_id {
            let _ = cmd
                .create_response(
                    &ctx.http,
                    CreateInteractionResponse::Message(
                        CreateInteractionResponseMessage::new()
                            .content("Bạn không có quyền.")
                            .ephemeral(true),
                    ),
                )
                .await;
            return;
        }
        let guild = match cmd.guild_id {
            Some(g) => g.get(),
            None => return,
        };
        let mut amount = 0i64;
        for o in cmd.data.options() {
            if let ("amount", ResolvedValue::Integer(n)) = (o.name, &o.value) {
                amount = *n;
            }
        }
        let _ = cmd
            .create_response(
                &ctx.http,
                CreateInteractionResponse::Defer(
                    CreateInteractionResponseMessage::new().ephemeral(true),
                ),
            )
            .await;
        let text = if amount < 1 {
            "Số tiền không hợp lệ.".to_string()
        } else {
            self.transfer_from_bot(ctx, guild, cmd.user.id.get(), amount).await
        };
        let _ = cmd
            .edit_response(&ctx.http, EditInteractionResponse::new().content(text))
            .await;
    }

    // ---------- Nút bấm ----------

    async fn on_component(&self, ctx: &Context, comp: ComponentInteraction) {
        let id = comp.data.custom_id.clone();
        let parts: Vec<&str> = id.split(':').collect();
        if parts.len() < 2 {
            return;
        }
        let requester: u64 = parts[1].parse().unwrap_or(0);

        if comp.user.id.get() != requester {
            let _ = comp
                .create_response(
                    &ctx.http,
                    CreateInteractionResponse::Message(
                        CreateInteractionResponseMessage::new()
                            .content("Không phải của bạn.")
                            .ephemeral(true),
                    ),
                )
                .await;
            return;
        }

        match parts[0] {
            "cancel" => {
                let _ = comp
                    .create_response(
                        &ctx.http,
                        CreateInteractionResponse::UpdateMessage(
                            CreateInteractionResponseMessage::new()
                                .content("Đã hủy.")
                                .components(vec![]),
                        ),
                    )
                    .await;
            }
            "give" => {
                let amount: i64 = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
                let ts: u64 = parts.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
                if now_secs().saturating_sub(ts) > 120 || amount < 1 {
                    let _ = comp
                        .create_response(
                            &ctx.http,
                            CreateInteractionResponse::UpdateMessage(
                                CreateInteractionResponseMessage::new()
                                    .content("Yêu cầu đã hết hạn, hãy nhắn lại.")
                                    .components(vec![]),
                            ),
                        )
                        .await;
                    return;
                }
                let guild = match comp.guild_id {
                    Some(g) => g.get(),
                    None => return,
                };
                let key = comp.message.id.get();
                {
                    let mut busy = self.busy.lock().await;
                    if !busy.insert(key) {
                        return; // đang xử lý, bỏ qua lần bấm thứ hai
                    }
                }
                let _ = comp
                    .create_response(&ctx.http, CreateInteractionResponse::Acknowledge)
                    .await;
                let text = self.transfer_from_bot(ctx, guild, requester, amount).await;
                let _ = comp
                    .edit_response(
                        &ctx.http,
                        EditInteractionResponse::new().content(text).components(vec![]),
                    )
                    .await;
                self.busy.lock().await.remove(&key);
            }
            _ => {}
        }
    }
}

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, ctx: Context, ready: Ready) {
        self.bot_id.store(ready.user.id.get(), Ordering::Relaxed);
        println!("Bot online: {}", ready.user.name);
        let commands = vec![
            CreateCommand::new("myid").description("Xem ID của bạn"),
            CreateCommand::new("give-money")
                .description("Chuyển tiền cho người khác")
                .add_option(
                    CreateCommandOption::new(CommandOptionType::User, "user", "Người nhận")
                        .required(true),
                )
                .add_option(
                    CreateCommandOption::new(CommandOptionType::Integer, "amount", "Số tiền")
                        .required(true)
                        .min_int_value(1)
                        .max_int_value(1_000_000),
                ),
            CreateCommand::new("bot-give")
                .description("Bot chuyển tiền của bot cho bạn (chỉ chủ bot)")
                .add_option(
                    CreateCommandOption::new(CommandOptionType::Integer, "amount", "Số tiền")
                        .required(true)
                        .min_int_value(1)
                        .max_int_value(1_000_000_000),
                ),
        ];
        if let Err(e) = Command::set_global_commands(&ctx.http, commands).await {
            eprintln!("Không đăng ký được lệnh slash: {e}");
        }
    }

    async fn message(&self, ctx: Context, msg: Message) {
        if msg.author.bot {
            return;
        }
        let bot_id = self.bot_id.load(Ordering::Relaxed);
        if bot_id == 0 {
            return;
        }
        let in_server = msg.guild_id.is_some();
        let mentioned = msg.mentions.iter().any(|u| u.id.get() == bot_id);
        if !(mentioned || !in_server) {
            return;
        }

        let text_in = strip_mention(&msg.content, bot_id);
        if text_in.trim().is_empty() {
            return;
        }
        let _ = msg.channel_id.broadcast_typing(&ctx.http).await;

        let context = self.build_context(&ctx, &msg, bot_id).await;
        let force = in_server
            && self.give_words.is_match(&text_in)
            && self.money_num.is_match(&text_in);
        let author = msg
            .author
            .global_name
            .clone()
            .unwrap_or_else(|| msg.author.name.clone());

        match self.ask_gemini(&context, &author, force).await {
            Ok(Gem::Give(amount)) if force => {
                if (1..=MAX_PER_REQUEST).contains(&amount) {
                    let uid = msg.author.id.get();
                    let row = CreateActionRow::Buttons(vec![
                        CreateButton::new(format!("give:{}:{}:{}", uid, amount, now_secs()))
                            .label("Xác nhận")
                            .style(ButtonStyle::Success),
                        CreateButton::new(format!("cancel:{}", uid))
                            .label("Hủy")
                            .style(ButtonStyle::Danger),
                    ]);
                    let _ = msg
                        .channel_id
                        .send_message(
                            &ctx.http,
                            CreateMessage::new()
                                .content(format!("Chuyển **{}** từ bot cho <@{}>?", amount, uid))
                                .reference_message(&msg)
                                .components(vec![row]),
                        )
                        .await;
                } else {
                    let _ = msg.reply(&ctx.http, "Số tiền không hợp lệ.").await;
                }
            }
            Ok(Gem::Give(_)) => {}
            Ok(Gem::Text(t)) => {
                for part in chunks(&t) {
                    let _ = msg.reply(&ctx.http, part).await;
                }
            }
            Err(e) => {
                let _ = msg.reply(&ctx.http, format!("Lỗi: {e}")).await;
            }
        }
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        match interaction {
            Interaction::Command(cmd) => self.on_command(&ctx, cmd).await,
            Interaction::Component(comp) => self.on_component(&ctx, comp).await,
            _ => {}
        }
    }
}

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();
    let token = env::var("DISCORD_TOKEN").expect("Thiếu DISCORD_TOKEN");

    let handler = Handler {
        http: reqwest::Client::new(),
        gemini_key: env::var("GEMINI_API_KEY").unwrap_or_default(),
        model: env::var("GEMINI_MODEL").unwrap_or_else(|_| "gemini-3.5-flash-lite".to_string()),
        unb_token: env::var("UNB_TOKEN").unwrap_or_default(),
        owner_id: env_u64("OWNER_ID"),
        log_channel: env_u64("LOG_CHANNEL_ID"),
        bot_id: AtomicU64::new(0),
        give_words: Regex::new(r"(?i)\b(give|đưa|cho|chuyển|gửi|xin)\b").unwrap(),
        money_num: Regex::new(r"(?i)\d+\s*(k|tr|nghìn|ngàn|triệu)\b|\b\d{4,}\b").unwrap(),
        usage: tokio::sync::Mutex::new(HashMap::new()),
        busy: tokio::sync::Mutex::new(HashSet::new()),
    };

    let intents = GatewayIntents::GUILD_MESSAGES
        | GatewayIntents::DIRECT_MESSAGES
        | GatewayIntents::MESSAGE_CONTENT;

    let mut client = Client::builder(&token, intents)
        .event_handler(handler)
        .await
        .expect("Không tạo được client");

    // Web server nhỏ để host kiểm tra "còn sống"
    tokio::spawn(async {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let port = env::var("PORT").unwrap_or_else(|_| "8080".to_string());
        match tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await {
            Ok(listener) => loop {
                if let Ok((mut sock, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        let mut buf = [0u8; 1024];
                        let _ = sock.read(&mut buf).await;
                        let _ = sock
                            .write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                            )
                            .await;
                    });
                }
            },
            Err(e) => eprintln!("Không mở được cổng {port}: {e}"),
        }
    });

    if let Err(e) = client.start().await {
        eprintln!("Bot dừng: {e}");
    }
}