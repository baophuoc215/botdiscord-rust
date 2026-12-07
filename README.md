<div align="center">

# 🦀 Discord Gemini Bot (Rust)

**Chat with Gemini in Discord, and let your members ask the bot for money in plain language.**

*"give me 5k"* → confirm button → done.

[![License: MIT](https://img.shields.io/badge/license-MIT-1d6b58)](LICENSE)
![Rust](https://img.shields.io/badge/rust-1.88%2B-CE422B?logo=rust&logoColor=white)
![serenity](https://img.shields.io/badge/serenity-0.12-5865F2?logo=discord&logoColor=white)
![Gemini](https://img.shields.io/badge/Gemini-API-4285F4?logo=google&logoColor=white)

[**Setup guide**](https://YOUR-GUIDE-LINK.vercel.app) · [Report a bug](../../issues) · [Request a feature](../../issues)

</div>

---

## ✨ Features

- 💬 **Gemini chat**: mention the bot or DM it. It reads the last few messages so replies stay in context.
- 💸 **Ask for money in plain words**: say `@bot give me 5k` and Gemini function calling understands it.
- ✅ **Confirm button**: only the person who asked can press it, and it expires after 2 minutes.
- 🧾 **Money log**: requests can be posted to a log channel for moderators.
- ⚡ **Slash commands**: `/give-money`, `/bot-give`, `/myid`.
- 🪶 **Light**: a single small binary, built with Rust and serenity.

## 🚀 Quick start

You do **not** need to edit any code.

1. **Fork** this repository.
2. Create a Discord bot at the [Developer Portal](https://discord.com/developers/applications) and turn on **Message Content Intent**.
3. Get a key at [Google AI Studio](https://aistudio.google.com/apikey).
4. Create an UnbelievaBoat token at [unbelievaboat.com/applications](https://unbelievaboat.com/applications), then open the **Authorization URL** on that page and pick your server (otherwise you get a 403 error).
5. Deploy your fork:
   - **Railway** (Railpack builds Rust automatically): add the variables below, including `RAILPACK_RUST_VERSION=1.88.0`, and choose a US region.
   - **Render (free)**: Web Service, Language **Docker**, Free instance, region **Ohio** or **Virginia**, then add an UptimeRobot **HTTP(s)** monitor (every 5 minutes) on your `https://….onrender.com` address so it does not sleep.
6. Open the logs. When you see `Bot online`, it is running.

### Environment variables

| Variable | Required | Description |
| --- | :---: | --- |
| `DISCORD_TOKEN` | ✅ | Discord bot token |
| `GEMINI_API_KEY` | ✅ | Gemini API key |
| `UNB_TOKEN` | for money features | UnbelievaBoat API token |
| `OWNER_ID` | for `/bot-give` | Your Discord user ID (run `/myid`) |
| `LOG_CHANNEL_ID` | optional | Channel that logs money requests |
| `GEMINI_MODEL` | optional | Model name, default `gemini-3.5-flash-lite` |
| `RAILPACK_RUST_VERSION` | Railway only | Pins the Rust version, use `1.88.0` |

Run locally with [rustup](https://rustup.rs): copy `.env.example` to `.env`, then `cargo run --release`.

## ⌨️ Commands

| Command | Description |
| --- | --- |
| `@bot give me 5k` | Ask the bot for money (with confirm button) |
| `/give-money` | Send money to another member |
| `/bot-give` | Owner only: move money from the bot to yourself |
| `/myid` | Show your Discord user ID |

## ⚠️ Good to know

- **Never commit tokens or keys.** If one leaks, regenerate it right away.
- Gemini may reject some hosting IP ranges with "User location is not supported". If that happens, redeploy in another region (a US one worked for the Python version).
- By default there is almost no limit on requests. Tune `MAX_PER_REQUEST`, `MAX_PER_DAY` and `COOLDOWN` at the top of `src/main.rs`.
- The bot can only give out money it holds in UnbelievaBoat.
- Never run the same bot token in two places, or the bot will answer several times.
- Free hosting has limits (Render Free is about 750 instance hours per month, enough for one bot; Railway's free credit is small).

## 💬 A small request

If you like this project, please share it by linking to this repository instead of re-uploading the code. A ⭐ helps other people find it.

## 📄 License

[MIT](LICENSE)

## See python version:
https://github.com/baophuoc215/botdiscord
