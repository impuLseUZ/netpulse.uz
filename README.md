<div align="center">

<img src="images/icon.png" width="96" height="96" alt="">

# NetPulse

**«Tarmog'ingiz pulsi» / “The pulse of your network”**

SSH, SFTP va FTP klienti, ma'lumotlar bazalari va tarmoq vositalari bitta dasturda<br>
An SSH, SFTP and FTP client, databases and network tools in one desktop app

[**Yuklab olish / Download**](https://github.com/impuLseUZ/netpulse.uz/releases/latest) &nbsp;·&nbsp; [netpulse.uz](https://netpulse.uz) &nbsp;·&nbsp; [O'zbekcha](#ozbekcha) &nbsp;·&nbsp; [English](#english) &nbsp;·&nbsp; [Privacy policy](#privacy-policy)

<img src="images/hosts.webp" alt="NetPulse window: saved servers and the list of network tools">

<img src="images/ssh.webp" width="49%" alt="SSH terminal in its own tab"> <img src="images/sftp.webp" width="49%" alt="SFTP: this computer on the left, the server on the right">

</div>

## O'zbekcha

NetPulse — tizim administratorlari va dasturchilar uchun desktop dastur. U SSH, SFTP va FTP klientini, ma'lumotlar bazalari bilan ishlashni va kundalik tarmoq vositalarini bitta oynada birlashtiradi: terminal ochish, fayl yuborish, bazaga so'rov yozish, tarmoqni skanerlash yoki DNS yozuvlarini ko'rish uchun alohida dasturlar kerak bo'lmaydi. Interfeys o'zbek, rus va ingliz tillarida, mavzusi qorong'i yoki yorug'.

Bu sahifada dasturning tayyor fayllari turadi. Savol yoki xato bo'lsa, [Issues](https://github.com/impuLseUZ/netpulse.uz/issues) bo'limiga yozing.

### Yuklab olish

Fayllar [so'nggi versiya sahifasida](https://github.com/impuLseUZ/netpulse.uz/releases/latest), «Assets» ro'yxatida.

| Tizim | Fayl | Izoh |
|---|---|---|
| Windows 10/11 | `NetPulse_*_x64-setup.exe` | o'rnatuvchi |
| Windows 10/11 | `NetPulse_*_x64-portable.exe` | o'rnatish shart emas; WebView2 kerak (Windows 11'da bor) |
| macOS | `NetPulse_*_aarch64.dmg` | Apple chiplari (M1 va yangiroq) uchun |
| macOS | `NetPulse_*_x64.dmg` | Intel protsessorlari uchun |
| Linux | `NetPulse_*_amd64.AppImage` | o'rnatish shart emas |
| Linux | `NetPulse_*_amd64.deb` | Debian va Ubuntu uchun |

> [!NOTE]
> Fayllar raqamli sertifikat bilan imzolanmagan, shuning uchun birinchi ishga tushirishda tizim ogohlantirish ko'rsatadi. Windows'da «More info», keyin «Run anyway» tugmasini bosing. macOS'da System Settings → Privacy & Security bo'limini ochib, «Open Anyway» tugmasini bosing.

### Imkoniyatlar

**Ulanishlar**

- **Xostlar (SSH)**: har bir server alohida yorliqda ochiladi, unda faqat terminal turadi. Yozishni boshlasangiz, shu serverda avval ishlatilgan va ko'p uchraydigan buyruqlar ro'yxati chiqadi. Saqlamasdan ulanish uchun `user@host` yozish kifoya.
- **SFTP va FTP**: chapda shu kompyuter, o'ngda server. Fayllar fonda uzatiladi, uzilib qolganini takrorlash mumkin. Serverdagi matnli faylni shu yerning o'zida tahrirlash mumkin, kerak bo'lsa sudo orqali; oldingi versiyalari kompyuteringizda saqlanadi. FTPS ham ishlaydi.
- **Buyruqlar**: tez-tez kerak bo'ladigan buyruqlarni saqlab, bitta yoki bir nechta serverda birdaniga bajarish.
- **Zaifliklar**: Ubuntu va Debian serverlaridagi xavfli zaifliklar va ularni yopadigan yangilanishlar. Tekshiruv faqat siz tugmani bosganingizda ishlaydi, serverdan faqat tizim versiyasi va paketlar ro'yxati o'qiladi.
- **Ma'lumotlar bazalari**: PostgreSQL, MySQL va MariaDB. So'rovlar va ularning tarixi, natijani Excel, CSV, JSON yoki SQL faylga saqlash, jadvallarni o'zgartirish, server holati va zaxira nusxa. Faqat serverdan ko'rinadigan bazani saqlangan SSH xost orqali ochish mumkin.
- **Redis**: kalitlarni qidirish va o'zgartirish, JSON hujjatlar, buyruqlar konsoli va server holati.
- **Server holati**: Linux serverining protsessori, xotirasi, disklari, jarayonlari va portlari, nginx va Apache saytlariga kelgan so'rovlar, xizmatlar va saytlar xatolari. Serverga hech narsa o'rnatilmaydi.
- **Tunnellar**: mahalliy, masofaviy va SOCKS5. MySQL, PostgreSQL, Redis va MongoDB uchun tayyor sozlamalar bor.
- **SSH kalitlari**: Ed25519 yoki RSA kalitini yaratish yoki mavjudini qo'shish.

**Tarmoq**

- **Tarmoq va port skaneri**: mahalliy tarmoqdagi qurilmalarning IP manzili, nomi, MAC manzili va ishlab chiqaruvchisi, ochiq portlar va ularda ishlayotgan xizmatlar. Wake-on-LAN orqali qurilmani yoqish.
- **Lokal portlar**: shu kompyuterda qaysi jarayon qaysi portni tinglayotgani.
- **Marshrut kuzatuvi**: har bir hop bo'yicha kechikish, yo'qotish va jitter, hamda muammo qayerda boshlangani haqida oddiy tushuntirish.
- **Ping va portlar**: bir martalik yoki grafikli uzluksiz ping, TCP portlarini tekshirish.

**Manzillar va DNS**

- **IP kalkulyator**: tarmoq va broadcast manzili, xostlar diapazoni, maska, quyi tarmoqlarga bo'lish.
- **DNS yozuvlari**: A, AAAA, MX, NS, TXT va PTR, SSL sertifikati va WHOIS. DNS-serverni tanlash mumkin.
- **IP joylashuvi**: mamlakat, shahar va provayder yuklab olinadigan oflayn bazadan aniqlanadi.

**Saytlar va xizmatlar**

- **Monitoring**: dastur ochiq turganda sayt, port yoki xostni fonda tekshiradi, javob bermay qolsa bildirishnoma ko'rsatadi.
- **Subdomenlar**: sertifikat jurnallari va DNS orqali qidirish.
- **HTTP tekshiruvchi**: so'rov yuborib, javob, sarlavhalar va vaqtlarni ko'rish. So'rovlar to'plamlari, muhitlar va cURL'dan import bor.

**Yordamchi vositalar**

- **Parol generatori**: uzunligi va belgilar to'plamini tanlash mumkin.
- **Kodlash va xeshlar**: JWT, Base64, URL, xeshlar va HMAC. Hammasi shu kompyuterda hisoblanadi.

Skaner, marshrut, DNS va monitoring natijalarini CSV yoki JSON faylga saqlash mumkin.

### Ma'lumotlaringiz

- Xostlar va sozlamalar faqat shu kompyuterda, foydalanuvchi profilida saqlanadi. Portativ versiyada ham shunday.
- Saqlangan parollar va SSH kalitlari shifrlanadi. Asosiy kalit operatsion tizimning o'z omborida turadi: Windows Credential Manager, macOS Keychain yoki Linux'da Secret Service.
- Dasturga kirish uchun parol qo'yish mumkin. U saqlangan parollar, kalitlar va buyruqlarni ham shifrlaydi. Unutilgan parolni tiklab bo'lmaydi.
- SSH serverga birinchi ulanishda uning kalitini tasdiqlaysiz. Kalit keyinchalik o'zgarsa, dastur ogohlantiradi va siz tasdiqlamaguningizcha ulanmaydi.
- Hamma saqlangan ma'lumotlarni parol bilan shifrlangan bitta faylda boshqa kompyuterga ko'chirish mumkin.
- Ishga tushganda va kuniga bir marta dastur yangi versiya bor-yo'qligini GitHub'dan so'raydi va uni fonda yuklab oladi. Yangilanish faqat siz tugmani bosganingizda o'rnatiladi, tekshiruvni sozlamalarda o'chirish mumkin. Portativ versiya va `.deb` faqat yangi versiya haqida xabar beradi.
- Telemetriya yo'q. Batafsil: [Privacy policy](#privacy-policy).

## English

NetPulse is a desktop app for system administrators and developers. It puts an SSH, SFTP and FTP client, databases and everyday network tools in one window, so opening a terminal, uploading a file, querying a database, scanning a network or looking up DNS records doesn't take a separate program each time. The interface is in Uzbek, Russian and English, with a dark and a light theme.

This page holds the ready-made files of the app. If you have a question or found a bug, write in [Issues](https://github.com/impuLseUZ/netpulse.uz/issues).

### Download

The files are on the [latest release page](https://github.com/impuLseUZ/netpulse.uz/releases/latest), under “Assets”.

| System | File | Note |
|---|---|---|
| Windows 10/11 | `NetPulse_*_x64-setup.exe` | installer |
| Windows 10/11 | `NetPulse_*_x64-portable.exe` | no installation; needs WebView2 (included in Windows 11) |
| macOS | `NetPulse_*_aarch64.dmg` | for Apple chips (M1 and newer) |
| macOS | `NetPulse_*_x64.dmg` | for Intel processors |
| Linux | `NetPulse_*_amd64.AppImage` | no installation |
| Linux | `NetPulse_*_amd64.deb` | for Debian and Ubuntu |

> [!NOTE]
> The files are not signed with a publisher certificate, so the system shows a warning on first launch. On Windows, click “More info”, then “Run anyway”. On a Mac, open System Settings → Privacy & Security and click “Open Anyway”.

### Features

**Connections**

- **Hosts (SSH)**: every server opens in its own tab with nothing but the terminal in it. As you type, a list offers the commands already used on that server and common ones. To connect without saving a host, type `user@host`.
- **SFTP and FTP**: this computer on the left, the server on the right. Files transfer in the background, and a failed transfer can be retried. You can edit a text file right on the server, through sudo if needed; its previous versions stay on your computer. FTPS works too.
- **Commands**: save the commands you need often and run them on one server or several at once.
- **Vulnerabilities**: dangerous vulnerabilities on Ubuntu and Debian servers and the updates that close them. The check runs only when you press the button and reads just the system version and the package list from the server.
- **Databases**: PostgreSQL, MySQL and MariaDB. Queries with a history, results saved to Excel, CSV, JSON or SQL, table changes, server status and backups. A database that only the server can see opens through a saved SSH host.
- **Redis**: find and edit keys, JSON documents, a command console and server status.
- **Server status**: CPU, memory, disks, processes and ports of a Linux server, requests to nginx and Apache sites, errors of services and sites. Nothing is installed on the server.
- **Tunnels**: local, remote and SOCKS5, with presets for MySQL, PostgreSQL, Redis and MongoDB.
- **SSH keys**: create an Ed25519 or RSA key, or add an existing one.

**Network**

- **Network and port scanner**: IP address, name, MAC address and vendor of the devices on the local network, open ports and the services behind them. Wake-on-LAN turns a device on.
- **Local ports**: which process listens on which port of this computer.
- **Route trace**: latency, loss and jitter for every hop, with a plain explanation of where the problem starts.
- **Ping & ports**: one-off ping or continuous ping with a chart, and TCP port checks.

**Addresses & DNS**

- **IP calculator**: network and broadcast address, host range, mask, subnetting.
- **DNS records**: A, AAAA, MX, NS, TXT and PTR, the SSL certificate and WHOIS. You can choose the DNS server.
- **IP location**: country, city and provider from a downloadable offline database.

**Sites & services**

- **Monitoring**: while the app is open, it checks a site, port or host in the background and notifies you when it stops responding.
- **Subdomains**: search through certificate logs and DNS.
- **HTTP inspector**: send a request and see the response, headers and timings. It has request collections, environments and cURL import.

**Utilities**

- **Password generator**: choose the length and the character sets.
- **Encoding & hashes**: JWT, Base64, URL, hashes and HMAC. Everything is computed on this computer.

Results of the scanner, route trace, DNS and monitoring can be saved as CSV or JSON.

### Your data

- Hosts and settings are stored only on this computer, in the user profile. The portable version does the same.
- Saved passwords and SSH keys are encrypted. The master key is kept in the system's own store: Windows Credential Manager, macOS Keychain or Secret Service on Linux.
- You can set a password for opening the app. It also encrypts the saved passwords, keys and commands. A forgotten password can't be recovered.
- You confirm an SSH server's key on the first connection. If the key changes later, the app warns you and doesn't connect until you confirm the new one.
- Everything you saved can be moved to another computer in one file, encrypted with a password.
- On startup and once a day the app asks GitHub whether there is a new version and downloads it in the background. An update is installed only when you press the button, and you can turn the check off in the settings. The portable version and the `.deb` package only tell you about a new version.
- There is no telemetry. See the [privacy policy](#privacy-policy).

## Code signing policy

The files are not signed with a publisher certificate. To make sure that a file arrived unchanged, compare its SHA-256 checksum with the one shown next to it on the release page, under “Assets”.

Updates that the app downloads itself are signed with NetPulse's own key. The app installs an update only if the signature matches.

## Privacy policy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it, with two exceptions made automatically:

- **Updates:** reads the list of versions from GitHub Releases on start and once a day, and downloads a new version in the background. Both can be turned off in Settings → Updates; the update is installed only when the user presses the button.
- **Public IP address** shown in the “IP location” section: requested when that section is opened, from `api.ipify.org`, with `speed.cloudflare.com/cdn-cgi/trace` as a fallback.

Both are plain HTTPS requests that send no personal data beyond what any web request carries (the user's IP address).

The SSH, file, database and network tools contact the hosts the user enters, and some of them use public services on the user's request: `crt.sh` (subdomain search), RDAP/WHOIS registries (WHOIS), `download.db-ip.com` (IP geolocation database download), DNS servers chosen by the user. The vulnerability check downloads public lists of fixes from `security-metadata.canonical.com`, `salsa.debian.org`, `www.cisa.gov`, `services.nvd.nist.gov`, `api.osv.dev`, `api.github.com` and `endoflife.date` and compares them on this computer: server addresses and package lists are not sent anywhere. No telemetry, analytics or crash reports are collected.

## License

NetPulse is free to use at home and at work. Selling it, distributing modified copies or presenting it as your own is not allowed: see [LICENSE](LICENSE). Versions 2.0–2.3 were released under the [MIT license](licenses/MIT-2.0-2.3.txt).

© 2026 [impuLseUZ](https://github.com/impuLseUZ), [netpulse.uz](https://netpulse.uz)
