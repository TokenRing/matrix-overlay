# Translating Matrix Overlay

Thank you for helping! You don't need to know how to program. All of the app's text lives in plain
text files, one per language, and translating means editing one of those files.

## Add a new language

1. **Copy** [`app/ui/lang/en.json`](../app/ui/lang/en.json) to a new file named after your language's code,
   in the same folder: `de.json` for German, `es.json` for Spanish, `pt-BR.json` for Brazilian Portuguese,
   and so on. Use the standard two-letter code ([list](https://en.wikipedia.org/wiki/List_of_ISO_639_language_codes)),
   plus a region only when the variants really differ.
2. **Translate the text on the right side** of each line. Leave the left side (the key) exactly as it is:

   ```json
   "tray.quit": "Quit",           ← English
   "tray.quit": "Beenden",        ← German: same key, translated text
   ```

3. **Keep anything in `{curly braces}`** exactly as it is. The app fills those in, for example
   `"Recognised as {game}: the overlay shows here."` becomes "Recognised as Valheim: …". You can move
   them to wherever they belong in your sentence.
4. **Add your language** to [`app/ui/lang/languages.json`](../app/ui/lang/languages.json): its code, its name
   written in that language, and optionally your name or handle for the credits:

   ```json
   "de": { "name": "Deutsch", "rtl": false, "translators": "Your Name" }
   ```

   Set `"rtl": true` for right-to-left languages such as Arabic or Hebrew.
5. **Open a pull request** with those two files. That's all.

You don't have to translate everything at once. Any line you leave out (or delete) shows in English,
so a partial translation is still useful. You can also delete the `"_about"` line; it's just a note.

## Rules of thumb

- Keep the **tone** friendly and plain, written for gamers rather than programmers.
- Keep **product names** in English: Matrix, Element, Element Call, Steam, IGDB.com, Windows, and so on.
- Keep **file names and examples** like `hades2.exe` or `example.org` as they are.
- Settings labels are short. If your language is much longer, try to keep labels compact so they fit.
- The text must stay valid JSON: every line ends with a comma except the last, and quotes inside
  the text are written as `\"`.

## Check your file (optional)

If you have Python installed, this lists what's missing and catches the mistakes that would break
something (a changed `{placeholder}`, a mistyped key):

```
python app/tools/check_translations.py de
```

## How the app picks a language

It follows the Windows display language automatically and falls back to English. To test your
translation without changing Windows' language, quit Matrix Overlay, open
`%LOCALAPPDATA%\com.heiseheise.matrix-overlay\settings.json`, set `"language": "de"` (your code),
and start the app again. Set it back to `""` to follow Windows again.

## What isn't translated

- Names of ordinary keyboard keys (like "Page Up") come from Windows itself, so they're already in
  your keyboard's language. Only modifier and mouse button names ("Left Ctrl", "Mouse 4") are in the file.
- Hotkeys you recorded keep the name they had when you recorded them. Record them again to see them
  in a new language.
- Technical error details from servers (for example a network error code) appear as the server sent them.
- Third-party license texts in Credits & Licenses stay in their original language, as their authors wrote them.

## For developers

In the web pages, all text goes through `t("key")` or `t("key", { name: value })` (see `app/ui/common.js`).
On the Rust side it's `i18n::tr("key")` / `i18n::tr_with(...)`, reading the same files (`app/src-tauri/src/i18n.rs`).
When you add or change text, add the line to `en.json` first; other languages fall back to it until
translated. Changing the meaning of an existing English line? Give it a new key, so old translations
don't silently say the wrong thing.
