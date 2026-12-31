<div dir="rtl" align="center">

# Maksar

مكسر ستريمر كامل، بس داخل الكمبيوتر. اختار مايكك وسماعتك، والبرنامج يسوي شغل المكسر.

<a href="https://github.com/salemq8/maksar/releases/latest/download/Maksar_Windows.zip"><img src="docs/download.png" width="460" alt="حمّل Maksar لويندوز"></a>

**حمّل، فك الضغط، وشغّل `Maksar.exe`** · حوالي 2 ميجا · [كل الإصدارات](https://github.com/salemq8/maksar/releases)

<img src="docs/mixer.jpg" width="820" alt="صفحة Mixer: المكسر المرسوم فوق، ومستوى كل قناة تحته">

</div>

<div dir="rtl">

## شلون أشغّله؟

1. **حمّل** الملف `Maksar_Windows.zip` من الزر فوق.
2. **فك الضغط:** اضغط على الملف بالزر اليمين، واختر Extract All (استخراج الكل).
3. **شغّل:** افتح مجلد `Maksar`، واضغط مرتين على `Maksar.exe`.
4. من صفحة **System** اختر المايك والسماعة.

ما يحتاج تثبيت، وإعداداتك تنحفظ بمجلد `data` جنب البرنامج. إذا سكّرت النافذة يبقى شغال جنب الساعة.

> **انتبه**
>
> - البرنامج مو موقّع رقميًا، فممكن يطلع لك تنبيه من ويندوز أول مرة. إذا حمّلته من هالصفحة، اضغط More info وبعدها Run anyway.
> - هذي نسخة أولى، ومجربة على ويندوز 11 بس.

## شنو فيه؟

- **المايك:** Gate، وعزل للضجة، وإيكولايزر 10 نطاقات، وكمبريسر، وتخفيف حرف السين.
- **مؤثرات الصوت:** طبقة الصوت، وGender، وReverb، وEcho، وRobot، وMegaphone، وHardtune، ومعاها 6 أصوات جاهزة.
- **المكسر:** 4 فيدرات تختار قناة كل واحد، وكتم لكل قناة، وزر Cough وزر Bleep.
- **البرامج:** تحط كل برنامج على قناة Chat أو Game أو Music أو System، وتتحكم بمستواه بروحه.
- **Routing:** جدول 8 مداخل × 5 مخارج، تختار منه كل صوت وين يروح.
- **الأصوات (Sampler):** فيه 12 زر، تحط عليها ملفاتك أو تسجّل عليها على طول.
- **البروفايلات:** احفظ إعداداتك وبدّل بينها. ومعاها بروفايل جاهز اسمه **Isolation** يشيل صوت المروحة والمكيف والضجة، وما يغيّر باقي إعداداتك.
- **زر تحديث:** إذا نزلت نسخة جديدة يطلع لك زر أخضر تحت، ويحدّث البرنامج بروحه وإعداداتك تبقى.

<img src="docs/routing.jpg" width="820" alt="صفحة Routing: جدول المداخل والمخارج">

<table>
<tr>
<td><img src="docs/mic.jpg" alt="صفحة Mic: الـGate والعزل والإيكولايزر والكمبريسر"></td>
<td><img src="docs/effects.jpg" alt="صفحة Effects: مؤثرات الصوت"></td>
</tr>
</table>

## إذا صارت مشكلة

البرنامج يكتب اللي صار بملف `log.txt` داخل مجلد `data` اللي جنبه. افتح المجلد من أيقونة الملف فوق بصفحة البرنامج، وارسل الملف مع وصف المشكلة. فيه أسماء أجهزة الصوت عندك، وما فيه أي صوت.

> نسخة 0.1.0 ما فيها زر تحديث، فحمّل النسخة الجديدة من الزر فوق مرة وحدة بس، وانسخ مجلد `data` القديم جنب البرنامج الجديد عشان تبقى إعداداتك.

## الربط مع Discord وOBS

ويندوز ما يخلي برنامج عادي يطلع كمايك أو كجهاز صوت. عشان Discord يسمع **Chat Mic**، أو OBS ياخذ **Stream Mix** كجهاز، تحتاج كيبل صوت وهمي مثل [VB-CABLE](https://vb-audio.com/Cable/)، وبعدها تختاره من صفحة System. الربط مع Discord وOBS ما انجرب للحين.

باقي الأشياء تشتغل بدونه.

</div>

---

## English

Maksar is a mixer for streamers which only exists on the PC: choose a microphone and headphones, and it does the work of the hardware. The interface is in English.

**[Download for Windows](https://github.com/salemq8/maksar/releases/latest/download/Maksar_Windows.zip)**, extract the folder and run `Maksar.exe`. Nothing has to be installed. The program isn't signed, so Windows may show a warning the first time. This is a first version, and it was only tested on Windows 11.

Other programs can only pick up **Chat Mic** and **Stream Mix** as devices through a virtual audio cable, such as [VB-CABLE](https://vb-audio.com/Cable/). Using it with Discord and OBS hasn't been tested yet.

### Building it

With [Rust](https://rustup.rs) and the Visual Studio C++ build tools:

```
cargo build --release
```

- `cargo test` checks the sound processing, the settings and the server.
- `Maksar.exe --no-sound --port 14702 --data <folder>` opens only the interface, without any device. `node tools/ui_test.mjs http://127.0.0.1:14702/` uses it like a person would.
- `py -3 tools/release.py` builds and packs what's on the releases page. All three files belong to a release, the update button needs two of them.
- `node tools/update_test.mjs` tries out the update button with a pretend GitHub.

## Notices

The look of the interface is based on the [GoXLR Utility](https://github.com/GoXLR-on-Linux/goxlr-ui) (MIT, see [NOTICE.md](NOTICE.md)). Maksar isn't made or supported by TC-Helicon, Music Tribe or the GoXLR Utility.
