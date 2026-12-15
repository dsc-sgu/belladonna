# <img src="assets/icons/coin_purse.svg" width="36" height="36" alt=""> Белладонна

**Белладонна** &mdash; свободное настольное приложение для учёта личных расходов и объединения данных о покупках из разных источников. Оно позволяет собрать историю электронных чеков из сервиса ФНС России [«Мои чеки онлайн»](https://mco.nalog.ru/), дополнить её данными из [Anytype](https://anytype.io/) и хранить общую историю расходов локально.

Белладонна рассматривает каждую позчека как отдельную трату. Это позволяет учитывать покупки по категориям, сопоставлять их с расходами, внесёнными вручную в Anytype, и анализировать расходы за выбранный период.

## Возможности

- Загрузка списка чеков и фискальной детализации с интерактивным входом через Firefox. Поддерживаются несколько аккаунтов ФНС и импорт ранее выгруженных архивов;
- позиций чеков и других трат, фильтрация по датам, подсчёт общей суммы, просмотр связанных чеков и их фискальных реквизитов;
- Опциональный импорт и экспорт объектов через API Anytype с настройкой пространства, соответствий типов и полей, направлений обмена. Можно переносить в общую историю расходы без чека и подтверждать их соответствие позициям чеков;
- Синхронизация между несколькими источниками и хранилищами данных, в настоящий момент поддерживаются Мои чеки онлайн, Anytype и экспорт в JSON;
- Настраиваемое расписание синхронизации с визуальным редактором и поддержкой пятичастных cron-выражений.

Белладонна не является банковским клиентом и не выполняет платежи.

## Сборка и установка из исходников

### Варианты сборки

По умолчанию `belladonna` — библиотека Rust. Интерфейсы включаются независимо:

| Что собрать | Команда |
| --- | --- |
| Только библиотеку | `cargo build --locked` |
| Библиотеку и CLI | `cargo build --locked --features cli` |
| Библиотеку и GUI | `cargo build --locked --features desktop` |
| Библиотеку и оба интерфейса | `cargo build --locked --features cli,desktop` |

Интеграция Anytype также опциональна. Для её включения добавьте `anytype` к списку фич. Например, `--features cli,anytype` не требует Qt.

### Требования

Для сборки библиотеки и консольного приложения необходимы:

- Git;
- [Rust 1.100 или новее и Cargo](https://rustup.rs/);
- Linux: компилятор C/C++, компоновщик, системные заголовки и `pkg-config`, библиотеки разработки D-Bus и OpenSSL, системные сертификаты CA;
- для других ОС требуется уточнение.

Для графического интерфейса дополнительно требуются:

- Qt 6.10 или новее;
- Qt Base, Qt Declarative, в том числе приватные заголовки для QtBridge, Qt Quick, Qt Quick Controls, Qt Quick Layouts, Qt Quick Dialogs и поддержка SVG;
- `qmake` от выбранной установки Qt 6, компилятор ресурсов `rcc` и компилятор C++ с поддержкой C++17 или новее.

Для онлайн-синхронизации с ФНС дополнительно нужен Firefox из комплекта Playwright. Для хранения сессии ФНС и токена Anytype нужно доступное системное хранилище секретов. На Linux это служба Secret Service в пользовательском сеансе.

Инструкции ниже ориентированы на Linux. QtBridge также поддерживает Windows x64 и macOS arm64, но работоспособность Белладоны на этих платформах отдельно не заявляется. CLI без графического интерфейса не требует Qt.

#### Системные зависимости в Linux

Первая команда устанавливает общие зависимости для CLI и GUI, вторая &mdash; дополнительные зависимости графического интерфейса. Rust и Cargo установите отдельно через [rustup](https://rustup.rs/).

<details>
<summary>ALT Linux (p11 / Sisyphus)</summary>

```sh
sudo apt-get update
sudo apt-get install git gcc gcc-c++ make pkg-config libdbus-devel libssl-devel ca-certificates
sudo apt-get install qt6-base-devel qt6-declarative-devel qt6-svg-devel
```

В p10 системная версия Qt недостаточно новая. Для p11 и Sisyphus используйте актуальные пакеты своей ветки. Проверьте наличие приватных заголовков Qt и инструментов `qmake` и `rcc` в установленных пакетах разработки.

</details>

<details>
<summary>Arch Linux</summary>

```sh
sudo pacman -Syu --needed base-devel git pkgconf dbus openssl ca-certificates
sudo pacman -S --needed qt6-base qt6-declarative qt6-svg
```

```sh
export QMAKE=/usr/lib/qt6/bin/qmake
```

</details>

<details>
<summary>Fedora (44 и новее)</summary>

```sh
sudo dnf install git gcc gcc-c++ make pkgconf-pkg-config dbus-devel openssl-devel ca-certificates
sudo dnf install qt6-qtbase-devel qt6-qtbase-private-devel qt6-qtdeclarative-devel qt6-qtdeclarative-private-devel qt6-qtsvg-devel
```

</details>

<details>
<summary>Debian</summary>

```sh
sudo apt update
sudo apt install git build-essential pkg-config libdbus-1-dev libssl-dev ca-certificates
sudo apt install qmake6 qt6-base-dev qt6-base-private-dev qt6-declarative-dev qt6-declarative-private-dev qt6-svg-dev
sudo apt install qml6-module-qtquick qml6-module-qtquick-controls qml6-module-qtquick-layouts qml6-module-qtquick-dialogs qml6-module-qtquick-templates qml6-module-qtquick-window
```

Для графической сборки необходим репозиторий с Qt 6.10 или новее (например, Debian testing/unstable при наличии подходящей версии). В Debian 13 (Trixie) штатная версия Qt на текущий момент 6.8.2, поэтому для GUI потребуется отдельная установка более новой Qt. Для сборки только CLI системная версия Qt не имеет значения.

</details>

Если в репозиториях доступна только более старая версия Qt, установите подходящую версию через [Qt Online Installer](https://www.qt.io/download-qt-installer) или соберите Qt из исходников. Не смешивайте библиотеки и приватные заголовки разных версий Qt.

Убедитесь, что Cargo и `qmake` доступны:

```sh
rustc --version
cargo --version
qmake -query QT_VERSION
```

Если Qt 6 установлен отдельно или `qmake` относится к Qt 5, укажите путь к нужному инструменту перед сборкой:

```sh
export QMAKE=/path/to/qt6/bin/qmake
"$QMAKE" -query QT_VERSION
```

При использовании отдельной установки Qt добавьте её `bin` в `PATH`, а при необходимости `lib` &mdash; в `LD_LIBRARY_PATH`. Если в системе утилита называется `qmake6`, можно указать `export QMAKE="$(command -v qmake6)"`.

### Получение исходного кода

```sh
git clone --branch master https://github.com/dsc-sgu/belladonna.git
cd belladonna
```

### Подготовка Playwright для ФНС

Rust-версия использует `playwright-rs` **0.18.0**, которому соответствует драйвер Playwright **1.63.0**. Установите совместимый драйвер и Firefox от имени пользователя, который будет запускать Белладонну:

```sh
cargo install playwright-rs --version 0.18.0 --features cli --locked
playwright-rs install firefox
```

В поддерживаемых Playwright Linux-дистрибутивах можно одновременно установить необходимые системные библиотеки:

```sh
playwright-rs install --with-deps firefox
```

В других дистрибутивах установите недостающие зависимости Firefox средствами своего пакетного менеджера. Отдельная установка Node.js не требуется, она завендорена в драйвере. Установка в пользовательский кеш позволяет использовать драйвер и после удаления каталога `target/`.

Подробнее: [документация playwright-rs 0.18.0](https://github.com/padamson/playwright-rust/tree/v0.18.0).

### Сборка графического и консольного приложения

Из корня репозитория:

```sh
cargo build --release --locked --features cli,desktop --bins
```

Команда собирает оба исполняемых файла:

| Файл | Назначение |
| --- | --- |
| `target/release/belladonna` | Консольный интерфейс |
| `target/release/belladonna-gui` | Графический интерфейс Qt Quick |

На Windows исполняемые файлы имеют расширение `.exe`.

Запуск без установки:

```sh
./target/release/belladonna-gui
```

QML-файлы и иконка включаются в ресурсы исполняемого файла при сборке, поэтому отдельно копировать каталог `qml/` не нужно. Системные библиотеки Qt и используемые модули QML должны оставаться установленными.

### Установка через Cargo

Для установки обоих приложений в пользовательский каталог Cargo:

```sh
cargo install --path . --locked --features cli,desktop --bins
```

По умолчанию исполняемые файлы устанавливаются в `~/.cargo/bin` (или `$CARGO_HOME/bin`, если задан `CARGO_HOME`). Убедитесь, что этот каталог находится в `PATH`.

```sh
belladonna-gui
# либо
belladonna gui open
```

Команда `gui open` запускает графический бинарный файл рядом с консольным. При нестандартном размещении можно указать его путь через переменную окружения `BELLADONA_GUI_BINARY`.

Если сборка уже выполнена, в Linux вместо повторной компиляции через `cargo install` можно скопировать оба бинарных файла вручную:

```sh
install -Dm755 target/release/belladonna "$HOME/.local/bin/belladonna"
install -Dm755 target/release/belladonna-gui "$HOME/.local/bin/belladonna-gui"
```

Добавьте `~/.local/bin` в `PATH`, если это необходимо. Эти способы установки не создают ярлык в меню приложений и не регистрируют планировщик напоминаний автоматически.

### Установка с напоминаниями

Скриптам установки нужны оба исполняемых файла (`--features cli,desktop`): планировщик вызывает `belladonna reminders tick`.

В Linux скрипт устанавливает ярлык, комплект Playwright с Firefox и пользовательский таймер systemd. Передайте каталог сборки и выбранный каталог данных. [Установщик Linux](packaging/linux/install-user.sh)

Установщики Windows и macOS вызываются на целевой ОС после сборки. Третий параметр — каталог драйвера с node или node.exe и package/cli.js. [Windows](packaging/windows/install-user.ps1) · [macOS](packaging/macos/install-user.sh) · [Результаты проверок](docs/plans/02_VERIFICATION.md)

### Сборка только CLI

Если графический интерфейс не нужен, устанавливать Qt не требуется:

```sh
cargo build --release --locked --features cli --bin belladonna
```

Или сразу установите консольную утилиту:

```sh
cargo install --path . --locked --features cli --bin belladonna
```

## Первый запуск

При открытии базы сборкой без `anytype` подключения Anytype скрыты и не участвуют в синхронизации. Настройки, незавершённые отправки и импортированные данные сохраняются.

1. Запустите `belladonna-gui`. При первом открытии приложение создаст каталог данных и инициализирует базу SQLite.
2. На вкладке **«Синхронизация»** добавьте подключение к «Моим чекам онлайн» и укажите номер телефона.
3. При необходимости добавьте Anytype или назначение JSON. Для Anytype укажите адрес API (по умолчанию `http://127.0.0.1:31009`), токен, пространство и соответствия типов и полей. API Anytype должен быть доступен.
4. Выберите подключения, которые должны участвовать в обмене, и запустите синхронизацию. Если сохранённой сессии ФНС нет или ФНС отклонила её и продление, откроется Firefox. Пройдите капчу и подтвердите вход кодом. Белладона сохранит сессию для следующих запусков и продолжит загрузку.
5. Перейдите на вкладку **«Расходы»**, чтобы просмотреть общую историю и итог за выбранный период.

В мастере «Мои чеки онлайн» можно вставить готовый токен доступа ФНС. Белладона проверит токен при сохранении и использует его для следующей синхронизации. Когда ФНС отклонит введённый вручную токен, снова понадобится вход через Firefox.

Первый обмен с ФНС загружает всю доступную историю. При следующих обменах Белладона читает весь период с начала предыдущего завершённого обхода плюс один календарный месяц внахлёст. Например, если предыдущий завершённый обход начался 15 июля, следующий запуск прочитает чеки начиная с 15 июня, даже если его запустили только в октябре. Уже загруженные чеки остаются в истории.

Если ответ с детализацией чека не разбирается, Белладона показывает в консоли метод, путь, ключ чека, HTTP-статус и причину. Заголовок остаётся в истории, а обмен продолжает читать остальные чеки. В строке подключения нажмите **«Подробности…»**, чтобы открыть запрос и ответ в отдельном немодальном окне. Эти данные доступны и через `belladonna --format json sync status <RUN_ID>` в `details.fns_details` ошибки подключения. Тела сохраняются в локальной истории запусков и могут содержать данные чека. Диагностика включает тела HTTP и статус.

Можно настроить только ФНС и использовать приложение как локальную историю покупок, без Anytype и JSON-экспорта.

## Консольный интерфейс

Посмотреть доступные команды:

```sh
belladonna --help
belladonna connections --help
belladonna sync --help
```

Инициализация базы при работе без GUI:

```sh
belladonna init
```

Добавление подключения к ФНС и назначения JSON:

```sh
belladonna connections add fns-live --name "Мои чеки" --phone 79991234567
belladonna connections add json --name "Экспорт JSON" --output ./expenses.json
belladonna connections list
```

Каждое подключение получает собственный ID. Подставьте идентификаторы из вывода предыдущих команд:

```sh
belladonna connections select <ID_ФНС> <ID_JSON>
belladonna sync run
belladonna sync status
```

Здесь и далее значения в угловых скобках — заполнители, которые нужно заменить перед выполнением команды. `connections select` заменяет весь список выбранных подключений; `connections select --none` снимает выбор со всех.

Для машинной обработки вывод CLI можно получить в JSON:

```sh
belladonna --format json connections list
belladonna --format json sync status
```

Для остановки синхронизации из CLI используйте `Ctrl+C`. Настройка Anytype в текущем CLI не предусмотрена: воспользуйтесь графическим мастером.

### Импорт готового архива ФНС

Если вы ранее сохранили архив `receipts.json` с помощью стороннего экспортёра, его можно импортировать без повторной авторизации:

```sh
belladonna init
belladonna connections add fns --name "Архив ФНС" --account-id <ID_АККАУНТА_ФНС>
belladonna import fns-archive --connection <ID_ПОДКЛЮЧЕНИЯ> --input ./mco-archive/receipts.json
```

`--account-id` — идентификатор аккаунта ФНС, а не произвольное имя подключения; `--connection` — локальный ID, который возвращает команда добавления подключения.

### Напоминания

```sh
belladonna reminders show
belladonna reminders preview '0 18 * * 0'
belladonna reminders set '0 18 * * 0'
belladonna reminders enable
```

Пример правила: каждое воскресенье в 18:00 по системному часовому поясу. Для отключения используйте `belladonna reminders disable`.

Планировщик должен вызывать `belladonna reminders tick` каждую минуту. Команда проверяет расписание и, если наступил подходящий момент, отправляет уведомление. В Linux вызов должен выполняться с доступом к пользовательскому сеансу D-Bus и службе `org.freedesktop.Notifications` (например, через пользовательский таймер systemd в графическом сеансе). Само уведомление предлагает открыть приложение; оно не запускает обмен автоматически.

## Хранение данных

Каталоги по умолчанию:

| Система | Каталог |
| --- | --- |
| Linux | `$XDG_DATA_HOME/belladonna` или `~/.local/share/belladonna` |
| Windows | `%LOCALAPPDATA%/belladonna` |
| macOS | `~/Library/Application Support/belladonna` |

Основной файл базы — `belladonna.sqlite`. База использует режим SQLite WAL. Для резервного копирования воспользуйтесь средствами SQLite или скопируйте каталог после завершения всех процессов приложения.

Другой каталог данных можно выбрать как для GUI, так и для CLI:

```sh
belladonna-gui --data-dir ./my-data
belladonna --data-dir ./my-data init
```

## Разработка

Форматирование, статический анализ и тестирование:

```sh
cargo fmt --all
cargo clippy --locked --all-targets -- -W clippy::pedantic -D warnings
cargo test --locked --workspace
cargo test --locked --workspace --features cli
cargo test --locked --workspace --features cli,anytype
```

`--workspace` проверяет в том числе самостоятельный крейт `anytype`. В сборку приложения он входит только с одноимённой фичей.

При наличии зависимостей Qt можно дополнительно проверить графическую сборку:

```sh
cargo clippy --locked --all-targets --features desktop -- -W clippy::pedantic -D warnings
cargo test --locked --features desktop
cargo test --locked --features cli,desktop
```

См. также [предметное описание](docs/architecture/01_DOMAIN.md), [документацию проекта](docs/) и [правила коммитов и проверок](AGENTS.md). Архитектурная документация описывает в том числе целевую модель, а не только уже реализованное поведение.registry

## Лицензия

Авторские права (C) 2026 Студенческие клубы разработки

Данная программа является свободным программным обеспечением: вы можете распространять её и/или модифицировать в соответствии с условиями Стандартной общественной лицензии GNU Affero (GNU Affero General Public License), опубликованной Фондом свободного программного обеспечения (Free Software Foundation), версии 3.

Данная программа распространяется в надежде, что она будет полезной, но БЕЗ КАКИХ-ЛИБО ГАРАНТИЙ, в том числе без подразумеваемых гарантий КОММЕРЧЕСКОЙ ПРИГОДНОСТИ или ПРИГОДНОСТИ ДЛЯ КОНКРЕТНОЙ ЦЕЛИ. Подробнее см. Стандартную общественную лицензию GNU Affero.

Вы должны были получить копию Стандартной общественной лицензии GNU Affero вместе с данной программой. Если это не так, см. https://www.gnu.org/licenses/.
