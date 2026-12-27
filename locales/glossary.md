# Glossary

One Arabic term for each concept. Every string in `ar.ftl` uses these
terms. A string that brings a new concept adds its line here in the same
change.

## How the text is written

- **Arabic:** Modern Standard Arabic, warm and brief. Say what the English
  means, not its words. A sentence stays in one language; only product
  names (VANTA, Wallpaper Engine, NVIDIA, AMD, Intel, Discord, Steam) keep
  their Latin letters.
- **English:** sentence case, plain words, no jargon, no exclamation marks.
- A value is given in a full sentence with its unit: «حرارة المعالج 86°».
- A count agrees with its number: «يوم واحد»، «يومان»، «3 أيام»، «11 يوماً»،
  «100 يوم». The strings give a form for each (see `ar.ftl`).
- An action that deletes something or changes Windows as a whole says what
  it does and that it can be undone.

The notes name other words 0.1.0 used for the same concept; those strings
move to the term given here.

## The app

| English | Arabic | Notes |
| --- | --- | --- |
| VANTA | VANTA | Never translated. |
| Windows | ويندوز | Also «ويندوز 11». 0.1.0 wrote it in Latin letters. |
| Settings | الإعدادات | |
| Overview | نظرة عامة | |
| Status | الحالة | The status window. |
| Updates | التحديثات | One update: تحديث. To look for one: البحث. |
| Version (of VANTA) | الإصدار | «لديك الإصدار 0.1.0». A name with its number stands alone: «VANTA 0.2.0». |
| Release candidate | نسخة تجريبية | |
| Installer | المثبّت | |
| What's new | الجديد | One release's highlights: أبرز الجديد. |
| General | عام | |
| About | حول | |
| Quit | خروج | |
| Notifications | الإشعارات | Windows' notifications, VANTA's included. 0.1.0 also wrote «التنبيهات», which is Alerts. |
| Do not disturb | عدم الإزعاج | |
| Notification area (tray) | — | Say where it is: «بجانب الساعة». |
| Diagnostics | التشخيص | Debug log: سجل التشخيص. |
| Logs | السجلات | What VANTA wrote of itself. A file: «ملف السجل». |
| Self-test, a check | الفحص الذاتي، الفحص | «ابدأ الفحص». Its report: تقرير الفحص. |
| Credits and licences | الشكر والرخص | One licence: رخصة. |
| Icon library | مكتبة الأيقونات | Iconify's; a shape in it is «أيقونة». |
| Where VANTA connects | أين يتصل VANTA | It «يسأل» an address, and «ينزّل» from it. |
| Backup | النسخ الاحتياطي | One backup: نسخة احتياطية. |
| Optional components | المكونات الاختيارية | |
| Language | اللغة | |
| Font | الخط | |
| Light, Dark | فاتح، داكن | |
| Mode (light or dark) | الوضع | Windows' own word («اختيار الوضع»); a theme (ثيم) is the overlay's picture. |
| Normal (an option's ordinary value) | عادي | Not «افتراضي». |
| On, Off (a state) | مُفعّل، متوقف | The actions are «تشغيل» and «إيقاف». |
| Start-up, shut down (of Windows) | بدء التشغيل، إيقاف التشغيل | |
| Wizard | المعالج | As Windows calls it. |
| Tips | نصائح | |
| In front (a window or game) | في الواجهة | |
| Mouse | الماوس | As Windows calls it. A click: نقرة. |
| Key (of the keyboard) | مفتاح | Plural: المفاتيح. |
| Lock (keep in place) | قفل | «قفل طبقة الأداء». Not «تثبيت», which is Install. |
| Mark | علامة | A sign drawn on the screen; المؤشر is Pointer. |
| Videos folder | مقاطع الفيديو | As Windows names it. |

## Sections

| English | Arabic | Notes |
| --- | --- | --- |
| Overlay | طبقة الأداء | The readings shown over a game. |
| Island | الجزيرة | |
| Now playing (an island page) | قيد التشغيل الآن | |
| App mixer (an island page) | صوت التطبيقات | Each app's volume. |
| Quick actions (an island page) | إجراءات سريعة | |
| Focus timer (an island page) | مؤقّت التركيز | Its two times: تركيز، استراحة. |
| Pointing, Clicking (how the island opens) | الإشارة، النقر | |
| Notch | النوتش | |
| Template (the overlay's shape and layout) | القالب | Plural: القوالب. Notch: النوتش; Pill: كبسولة; Strip: شريط; Corner card: بطاقة في الزاوية; Minimal: بسيط; Vertical: عمودي. |
| Low impact (the overlay in a game) | تأثير منخفض | Hidden while the game holds the pointer. |
| Reading | القراءة | Plural: القراءات. One number of the overlay's. |
| Grip (what a row is dragged by) | المقبض | |
| Capture | التسجيل | The section; recording a video is also «التسجيل». |
| Instant replay | الإعادة الفورية | |
| Aesthetics | جمالية | The section for how Windows looks. |
| Apps | التطبيقات | One app: التطبيق. 0.1.0 also wrote «البرنامج» (App rules: «قواعد البرامج»). |
| Tweaks | تويكس | One tweak: تويك. |
| A tweak's state | مطبّق، غير مطبّق، تغيّر من مكان آخر | Applied, Not applied, Changed elsewhere: what Windows reads now. |
| A tweak's risk | آمن، للمراجعة، متقدّم | Safe, Review, Advanced. «متقدّم» is also the Advanced section and filter (macOS's word); it was «خيارات متقدمة». |
| Desktop | سطح المكتب | |
| Screen light and colour | إضاءة الشاشة والألوان | The Display section; 0.1.0 had «العرض» for Display. |
| Shortcuts | الاختصارات | One shortcut: اختصار. |
| Alerts | التنبيهات | One alert: تنبيه. VANTA's warnings about its readings. |
| Device health | حالة الجهاز | 0.1.0 had «الصحة» for Health. |
| Microphone | المايكروفون | Where space is tight: «المايك» («المايك مكتوم»). 0.1.0 wrote «الميكروفون». |

## Pages

Each sidebar page's description: one sentence under its title (02 §8),
saying what the page is for. The titles are the section names above.

| Page | English | Arabic |
| --- | --- | --- |
| Overview | What your computer is doing now, and what VANTA is doing. | ما يجري في جهازك الآن، وما يفعله VANTA. |
| Overlay | The readings shown over your games: which ones, where and how they look. | القراءات التي تظهر فوق ألعابك: أيّها، وأين، وبأي شكل. |
| Island | A panel of music, sound, to-dos and more that opens from the overlay. | لوحة للموسيقى والصوت والمهام وغيرها، تنفتح من طبقة الأداء. |
| Capture | Record your screen, and keep the last moments with instant replay. | سجّل شاشتك، واحتفظ بآخر اللحظات بالإعادة الفورية. |
| Microphone | A clearer voice in every app: less noise, a steady volume. | صوت أوضح في كل التطبيقات: ضجيج أقل ومستوى صوت ثابت. |
| Aesthetics | How Windows looks: kits, the taskbar, the clock and the windows. | شكل ويندوز: الأطقم وشريط المهام والساعة والنوافذ. |
| Apps | Change the icon of any app you see, and put it back whenever you like. | غيّر أيقونة أي تطبيق تراه، وأرجعها متى شئت. |
| Desktop | Your wallpaper: pictures, videos and Wallpaper Engine. | خلفيتك: صور ومقاطع فيديو وWallpaper Engine. |
| Tweaks | Windows settings for games, privacy and speed; each one can be undone. | إعدادات ويندوز للألعاب والخصوصية والسرعة، ويمكن التراجع عن كل منها. |
| Screen light and colour | Your screen's light and colour, set with simple tests, one screen at a time. | إضاءة شاشتك وألوانها، تضبطها باختبارات بسيطة، كل شاشة على حدة. |
| Device health | How your disks, battery, memory and temperatures are doing. | حال الأقراص والبطارية والذاكرة والحرارة في جهازك. |
| Alerts | Warnings when a reading goes too far, and when they stay quiet. | تنبيهات حين تتجاوز قراءة حدّها، ومتى تبقى صامتة. |
| Shortcuts | The keys that run VANTA's actions; any keys you like. | المفاتيح التي تشغّل إجراءات VANTA، أيّ مفاتيح تشاء. |
| General | Appearance, language, starting with Windows, updates and backup. | المظهر واللغة والتشغيل مع ويندوز والتحديثات والنسخ الاحتياطي. |

## Games

| English | Arabic | Notes |
| --- | --- | --- |
| Game | اللعبة | Plural: الألعاب. |
| Game profile | ملف اللعبة | Plural: ملفات الألعاب. |
| Game Optimizer | مُحسِّن الألعاب | |
| Anti-cheat | الحماية من الغش | |
| Capture from inside the game | التقاط من داخل اللعبة | Experimental: «(تجريبي)» after it. |

## Looks

| English | Arabic | Notes |
| --- | --- | --- |
| Glass | زجاجي | Describes a surface: «شريط مهام زجاجي». |
| Clear (glass) | شفاف | |
| Frosted (glass) | مُثلّج | |
| Liquid (glass) | سائل | |
| Satin (glass) | ساتان | |
| Smoked (glass) | مُدخَّن | |
| Solid (surface) | مُصمَت | Not glass: the surface's own colour. |
| Kit | طقم | Plural: الأطقم. My kit: طقمي. |
| Theme | ثيم | Plural: ثيمات. A theme is worn: "is on", مفعّل. |
| Zoom (of a picture) | التكبير | Not «التقريب». |
| Look | الشكل | 0.1.0 also wrote «المظهر» (Taskbar look); that word is Appearance. |
| Appearance | المظهر | How VANTA's own window looks. |
| Accent colour | لون التمييز | |
| Taskbar | شريط المهام | As Windows calls it. |
| VANTA bar | شريط VANTA | The taskbar VANTA draws in place of Windows'. |
| Handy extras | إضافات مفيدة | Tweaks: what VANTA does itself while it runs. |
| Middle click | النقر بالعجلة | «انقر بعجلة الماوس». |
| Kept on top (a window) | في المقدمة | «إبقاء النافذة في المقدمة»، «تبقى في المقدمة». |
| See-through (a window) | شفافية النوافذ | |
| Layout (of the bar) | التخطيط | Where the bar's buttons and apps go. Its choices: «ويندوز»، «في المنتصف»، «مقسّم»، «تخصيص». |
| Centred (layout) | في المنتصف | One group in the middle of the bar. |
| Split (layout) | مقسّم | Three islands: start, middle and end. |
| Custom (layout) | تخصيص | The user's own arrangement. |
| Edit layout | تعديل التخطيط | The mode where the bar's parts are dragged between zones; it ends with «تم». |
| Floating (bar) | عائم | Away from the screen's edge, with rounded ends. |
| Material (of the bar, of the window) | الخامة | What it is laid on: a glass, a colour or a gradient. |
| Plate (of an app) | الخلفية | What lies behind an app on the bar: «لون الخلفية». |
| Glow (mark) | توهّج | A soft light behind a running app. |
| Magnify on hover | التكبير عند المرور | The app under the pointer grows, as on a dock. |
| Smart (hiding) | ذكي | The bar hides only while a window reaches under it. |
| Start menu | قائمة ابدأ | As Windows calls it; the button: «ابدأ». |
| Task view | عرض المهام | Windows' view of the open windows and desktops; 0.1.0's word («زر عرض المهام»). |
| Dock | الشريط السفلي | 0.1.0 also wrote «الـDock» once. |
| Widgets panel | لوحة الأدوات | Its widgets: الأدوات. Windows' own Widgets: «عناصر الواجهة». |
| Background | الخلفية | Plural: الخلفيات. |
| Icon pack | حزمة الأيقونات | |
| File Explorer | مستكشف الملفات | As Windows calls it. The process that draws the taskbar and desktop: «مستكشف ويندوز», as Task Manager names it. |
| Smart pause | الإيقاف التلقائي | |

## Capture

| English | Arabic | Notes |
| --- | --- | --- |
| Recording | التسجيل | To record: سجّل. A recording: تسجيل, plural تسجيلات. |
| Screenshot | لقطة شاشة | Plural: لقطات شاشة. 0.1.0 also wrote «صورة للشاشة». |
| Clipboard | الحافظة | As Windows calls it. |
| JPEG XR | JPEG XR | A picture that keeps an HDR screen's light. |
| Clip | مقطع | Plural: مقاطع. |
| Your videos (clips and recordings together) | مقاطعك | «صوتك مكتوم في مقاطعك». |
| Recovered (a recording) | استُعيد | A crash had cut it off. |
| Kept in (the replay) | مكانها المؤقت | Memory or a drive, until it is saved. |
| Recycle Bin | سلة المحذوفات | As Windows calls it. |
| Quality | الجودة | |
| In-game capture | التقاط من داخل اللعبة | |
| Part of the screen | جزء من الشاشة | The part chosen to record. Not «منطقة» (region). |
| Drag over (to choose) | اسحب فوق | |
| Codec | الترميز | H.264, HEVC and AV1 are written as they are. |
| Bitrate | معدل البت | |
| Key frame | الإطار الرئيسي | Plural: الإطارات الرئيسية. In a caption: صورة كاملة. |
| Rate control | ضبط الحجم | How the encoder keeps to a size or a quality. |
| Native (resolution, frame rate) | كالشاشة | |
| Sound track | مسار صوت | Plural: مسارات الصوت. |
| Left out (an app, of the sound) | مستثنى | To leave out: استثناء. |
| The PC's sound | صوت الجهاز | All that the PC plays. |
| Favourite (a clip, a picture) | مفضّل | Of several: المفضّلة. Never deleted by the limits. |
| Keep at most (GB) | أقصى مساحة | |
| Keep for (days) | مدة الاحتفاظ | |
| Deleted for good | يُحذف نهائياً | Not to the Recycle Bin. |
| Countdown | العد التنازلي | The seconds before a recording begins. |
| Chapter (of a video) | فصل | Plural: فصول. |
| To mark (a moment) | وضع علامة | «وُضعت علامة». A chapter begins there. |
| Webcam, camera | كاميرا الويب، الكاميرا | The row that chooses which one says «الكاميرا». |
| Over the video | فوق الفيديو | What is drawn over a recording. |
| Gallery (of captures) | المعرض | |
| Capture panel | لوحة التسجيل | |
| Trim | قص | The part that is cut out: الجزء. |
| Dropped frames | الإطارات الفائتة | |
| Encoder | المُرمِّز | What makes the video; the format it makes is «الترميز». |
| Test recording | تسجيل تجريبي | |

## Readings

| English | Arabic | Notes |
| --- | --- | --- |
| Processor (CPU) | المعالج | |
| Graphics card (GPU) | بطاقة الرسومات | |
| Memory (RAM) | الذاكرة | Video memory: ذاكرة الفيديو. |
| Drive | القرص | Plural: الأقراص. |
| Network | الشبكة | |
| Usage | الاستخدام | «استخدام المعالج»; English also says load. |
| Temperature | الحرارة | «حرارة المعالج 86°». Colour temperature: حرارة اللون. |
| Frame rate | معدل الإطارات | The unit: «60 إطاراً/ث»; with no number: «إطار/ث». |
| 1% low | أدنى 1% | «أدنى 1% من الإطارات». |
| Frame time | زمن الإطار | |
| Local Disk | قرص محلي | A drive with no label, as Explorer names it: «قرص محلي (D:)». |
| Megabits a second | ميغابت/ث | A network's rate: «2.4 ميغابت/ث». |
| Connection | الاتصال | The network adapter in use. |
| Not connected | غير متصل | |
| Brightness | السطوع | |
| Contrast | التباين | |
| HDR | HDR | As Windows writes it. |
| Warning, critical (a reading's level) | تحذير، حرج | |
| Gauge, meter | مقياس دائري، مقياس | |
| Units | غيغابايت، ميغابايت/ث، ملي ثانية، °م | Written in Arabic, the number first: «16 غيغابايت». |
| Remove (a drive) | إخراج | «إخراج القرص». |
| Standby (memory) | الاحتياطي | What Windows keeps in memory to open files faster; Task Manager's «مخزن مؤقتاً» counts it with more. |
| Committed (memory) | المحجوز | Task Manager writes «تم تعيين». |
| Page file | ملف ترحيل الصفحات | As Windows' Arabic names it. |
| Process | عملية | Plural: عمليات. «3 عمليات». |
| Battery | البطارية | Feminine: «تُشحن»، «تحمل»، «تآكلت». |
| Capacity (a battery's) | السعة | What it holds when full. |
| Wear (a battery's) | التآكل | «تآكلت 7.9%»: what it lost of what it held new. |
| Charge cycles | دورات الشحن | |
| Thermal zone | المنطقة الحرارية | Windows' own temperatures from the firmware (البرنامج الثابت). |
| Slowed for heat | التباطؤ بسبب الحرارة | Thermal throttling. |
| Fan | المروحة | Plural: المراوح. |
| Watt, watt-hour, volt | واط، واط ساعة، فولت | «50.9 واط ساعة». |
| System integrity | سلامة النظام | The Device health section on Windows' own state. |
| Windows Update | تحديث ويندوز | Windows' Arabic keeps the Latin name; VANTA writes «ويندوز» everywhere. |
| Device Manager | إدارة الأجهزة | As Windows' Arabic names it. |
| Driver | تعريف | Plural: تعريفات. |
| Up time | زمن التشغيل | As Task Manager's Arabic names it. |
| Fast startup, hibernation | بدء التشغيل السريع، الإسبات | |
| Restart | إعادة التشغيل | |
| Hardware errors | أخطاء العتاد | What the processor, the memory and the buses report (WHEA). |
| Code (Device Manager's) | الرمز | «الرمز 43». |
| Computer | الكمبيوتر | Where «الجهاز» could be read as one device. |
| Version, OS build | الإصدار، إصدار نظام التشغيل | As Settings > System > About names them. |
| Chipset | مجموعة الشرائح | «مجموعة شرائح Intel». |
| Network adapter, adapters | محوّل الشبكة، المحوّلات | |
| Check (a driver's page) | تحقّق | The button that opens the maker's driver page. |
| Router | الراوتر | Windows' Arabic says «البوابة الافتراضية» for the address; the card names the device. |
| Latency | زمن الاستجابة | |
| Packet loss | فقد الحزم | Never «الفقد» alone. |
| Link speed | سرعة الارتباط | As Settings' Arabic names it. |
| Mbps, Gbps | ميغابت/ث، غيغابت/ث | |
| Connection test | اختبار الاتصال | |
| Health score | تقييم حالة الجهاز | 0 to 100, over Device health's cards. |
| Points (of the score) | نقاط | One: نقطة. «يخصم 20 نقطة». |
| Needs a look, needs care | يحتاج إلى نظرة، يحتاج إلى عناية | The score's words under 80 and under 50. |
| Health report | تقرير حالة الجهاز | The page exported from Device health; the zip for an issue is «التقرير». |
| Document (a PDF) | مستند | |

## Microphone

| English | Arabic | Notes |
| --- | --- | --- |
| Noise suppression | عزل الضجيج | |
| Noise gate | بوابة الصوت | |
| Voice clarity | وضوح الصوت | |
| Compressor (evens out the level) | توحيد المستوى | |
| Output level | مستوى الخرج | |
| Volume | مستوى الصوت | |
| Muted | مكتوم | |
| Process (the microphone's sound) | معالجة | |
| Raw (sound VANTA did not process) | خام | «تسمعه التطبيقات خاماً». |
| Effect (in Windows' sound) | مؤثّر | |
| Audio enhancements | تحسينات الصوت | As Windows calls the setting. |
| Repair | إصلاح | |
| Profile (the sound's settings together) | الملف الصوتي | Chat: محادثة; Streaming: بث; Quiet room: غرفة هادئة; Noisy room: غرفة صاخبة; Custom: تخصيص. |
| Simple, Studio (the page's two views) | مبسّط، استوديو | |
| Bypass | بلا معالجة | Apps hear the microphone raw as long as it is on. |
| Boost (before everything else) | التقوية | |
| Rumble, Hum | الهدير، الطنين | Hum is the mains', 50 or 60 Hz. |
| Keys, clicks | النقرات | Of the keyboard and the mouse. |
| Gate | البوابة | A stage's short name; the card is «بوابة الصوت». |
| S sounds (de-esser) | الصفير | |
| Tone (the equaliser) | النبرة | Its curve: منحنى النبرة. |
| Band (of the equaliser) | النطاق | Bell: جرس; Shelf: رفّ. |
| Levelling (the compressor's stage) | التوحيد | The card is «توحيد المستوى». |
| Air | اللمعان | |
| Limiter, ceiling | المحدِّد، السقف | |
| Turned down (by how much) | مقدار الخفض | The gain reduction. |
| Noise engine: Neural, Lightweight, Classic | محرّك العزل: عصبي، خفيف، تقليدي | |
| Peak | ذروة | Plural: الذُّرى. |
| Decibel | ديسيبل | LUFS stays as it is. |
| Push to talk, push to mute | اضغط لتتكلم، اضغط للكتم | Held keys. In a sentence: «اختصار اضغط لتتكلم». |
| Mute the mic, unmute | كتم المايكروفون، إلغاء الكتم | |

## Actions

| English | Arabic | Notes |
| --- | --- | --- |
| On, Off | تشغيل، إيقاف | The actions; the states are «مُفعّل» and «متوقف». |
| Apply | تطبيق | |
| Undo | تراجع | Undo all: «تراجع عن الكل»; 0.1.0 wrote «التراجع عن الكل». |
| Restore | استعادة | |
| Install | تثبيت | |
| Options | خيارات | |
| Clean | نظّف | The button on Device health. |
| Free memory | حرّر الذاكرة | |
| Recommended | موصى به | «تحسين موصى به». |
| Experimental | تجريبي | |
| Under construction | قيد البناء | |
| Save | حفظ | |
| Cancel | إلغاء | |
| Back, Next | السابق، التالي | A wizard's buttons, as Windows' own wizards; any back button says «السابق» too. |
| Close | إغلاق | |
| Try again | حاول مجدداً | |

## The UI toolkit's Gallery (development builds)

| English | Arabic | Notes |
| --- | --- | --- |
| Gallery (of the UI toolkit) | المعرض | «معرض VANTA». Shown by development builds only. |
| Motion | الحركة | One movement: حركة. |
| Spring | النابض | Plural: النوابض. |
| Animation effects | تأثيرات الحركة | As Windows calls the setting. |
| Reduced motion, full motion | حركة مخففة، حركة كاملة | |
| Fade | تلاشٍ | «تلاشياً قصيراً». |
| Damping | التخميد | |
| Period (of a spring) | الزمن الدوري | |
| Millisecond | ملي ثانية | «120 ملي ثانية». |
| Card | البطاقة | «اختر البطاقة». |
| Pointer | المؤشر | The mouse pointer: «أشِر إلى البطاقة». |
| Space key, arrow keys | مفتاح المسافة، مفاتيح الأسهم | |
| Icon | أيقونة | Plural: الأيقونات. |
| Micro-interaction | تفاعل دقيق | Plural: التفاعلات الدقيقة; on the page switch: «التفاعلات». |
| Morph (of an icon) | تحوّل | «تتحوّل كل أيقونة إلى نظيرتها». |
| Shake | الاهتزاز | |
| Pulse ring | الحلقة النابضة | |
| Hold to confirm | الضغط المطوّل للتأكيد | To hold: «اضغط مطوّلاً». |
| Slide to confirm | السحب للتأكيد | |
| Magnetic | الجذب المغناطيسي | |
| Glare | اللمعة | |
| Confirmed | تم التأكيد | |
| Mirroring | الانعكاس | icons turned round right to left |
| Now recording | يجري التسجيل | the state, beside "Not recording" |
| Button kinds: primary, secondary, ghost, danger | أساسي، ثانوي، نصّي، خطر | A ghost button has no fill until the pointer is over it. |
| Icon button | زر أيقونة | Plural: أزرار الأيقونات. |
| States: at rest, hovered, pressed, focused, disabled | عادي، تحت المؤشر، مضغوط، عليه التركيز، معطّل | |
| Switch (on or off) | مفتاح التبديل | |
| Check box | خانة الاختيار | Mixed: مختلط. |
| Radio button | زر الاختيار | |
| Segmented control | عنصر مقسّم | Its indicator: العلامة («تنتقل العلامة إليه»). |
| Tab | تبويب | Plural: التبويبات. |
| Slider, range slider | المنزلق، منزلق النطاق | |
| Stepper | العدّاد | |
| Determinate, indeterminate (progress) | محدّد، غير محدّد | |
| Spinner | مؤشر الانتظار | Plural: مؤشرات الانتظار. |
| Placeholder (skeleton) | عنصر نائب | Plural: العناصر النائبة. |
| Badge | شارة | Plural: الشارات. |
| Chip | شريحة | Plural: الشرائح. |
| Key cap | رمز المفتاح | Plural: رموز المفاتيح. |
| Tooltip | تلميح | Plural: التلميحات. |
| Banner | لافتة | Plural: لافتات. |
| Quiet hours | ساعات الهدوء | |
| Game mode | وضع الألعاب | |
| Storage | التخزين | |
| Text field | حقل النص | Plural: حقول النص. |
| Search field | حقل البحث | |
| Note (the line under a field) | الملاحظة | |
| Select (drop-down list) | القائمة المنسدلة | Plural: القوائم المنسدلة. |
| Combo box | مربع التحرير والسرد | As Windows calls it. |
| Menu | القائمة | A menu of actions: «قائمة بالأوامر». Context menu: قائمة السياق; submenu: قائمة فرعية. |
| Popover | اللوحة المنبثقة | |
| Dialog | مربع الحوار | Plural: مربعات الحوار. As Windows calls it. |
| Side sheet | اللوحة الجانبية | |
| Toast | الإشعار المنبثق | Plural: الإشعارات المنبثقة. A notification VANTA shows in its own window. |
| Dimmed (the page under a dialog) | معتّمة | «فوق صفحة معتّمة». |
| Long list | القائمة الطويلة | A list of hundreds of rows, of which only those near the view are made. |
| Grid (of items) | الشبكة | «شبكة الأيقونات». A cell of it: خلية, plural خلايا. |
| DIP (a size in the Gallery) | بكسل | «2 بكسل». |
