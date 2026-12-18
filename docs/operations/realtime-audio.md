# RT-приоритет звукового потока (ADR-0010)

Решение (обновлено 18.12.2026): **права на приоритет выдаёт упаковка, а приложение применяет
уровни из настроек к трём частям раздельно** — аудиопоток движка (`realtime.priority`),
остальные потоки движка (`realtime.engine_priority`) и процесс UI (`realtime.ui_priority`).
Приложение не просит привилегий: без выданного `rtprio`/`RLIMIT_NICE` оно честно пишет
предупреждение и продолжает обычным приоритетом, а `realtime.require = true` превращает отказ
аудиопотока в отказ запуска.

## Зачем

Замер A05 (15 минут, петля 2 с, 48 кГц / 256 кадров): стоимость графа — 6 мкс медиана и 81 мкс
максимум, то есть 1,5 % периода. И при этом 3323 невольных переключения контекста за прогон,
635 мс суммарной задержки в очереди и максимальный интервал колбэка 14,6 мс — 2,74 периода. Поток
снимали с процессора в среднем 191 мкс за раз, и один раз — почти на три периода.

Вывод: на обычном десктопе `SCHED_OTHER` для звука недостаточно, и это не лечится оптимизацией
кода.

## Linux: кто на самом деле выдаёт приоритет

`CPUSchedulingPolicy` — свойство **сервиса**, а не scope: `systemd-run --user --scope -p
CPUSchedulingPolicy=fifo` отвечает `Unknown assignment`. Это распространённая ошибка рецептов, и
она проверена на живом systemd 260.

Дальше важно, у кого есть право менять политику. У обычного пользователя `ulimit -r` почти всегда
`0`, и тогда:

- `chrt -f 20 <cmd>` → `Operation not permitted`;
- пользовательский менеджер systemd тоже не имеет `CAP_SYS_NICE`: свойство принимается, но
  применяется с предупреждением `Failed to set scheduling policy, ignoring` — то есть **тихо не
  применяется**. Именно поэтому приложение измеряет политику и показывает её, а не верит юниту.

### Рабочий путь без root на каждый запуск: лимит `rtprio`

Лимит выдаётся один раз при установке (это и есть «упаковка»), после чего движок сам поднимает
поток аудио до `SCHED_FIFO`. В репозитории для этого есть модуль — `nixosModules.dj-audio-rt` из
`nix/module.nix`:

```nix
{
  inputs.hauler-dj.url = "git+file:///home/andy/projects/RUST/Hauler-DJ-Platform";

  imports = [ inputs.hauler-dj.nixosModules.dj-audio-rt ];
  services.dj-audio-rt = {
    enable = true;
    # realtimePriority = 20;   # по умолчанию 20
    # memlockUnlimited = true; # по умолчанию true
  };
  users.users.andy.extraGroups = [ "audio" ];
}
```

Модуль ставит `security.pam.loginLimits` для группы `audio` (`rtprio` и `memlock`), включает
`security.rtkit` (нужен PipeWire) и ничего не делает, пока `services.dj-audio-rt.enable = false`.
Проверено вычислением: при `enable = true` лимиты `rtprio 20` и `memlock unlimited` появляются, при
`realtimePriority = 30` и `memlockUnlimited = false` остаётся только `rtprio 30`, без `enable` —
пусто.

После `nixos-rebuild switch` и **повторного входа** (PAM применяет лимиты при логине):

```
ulimit -r            # должно стать 95, а не 0
chrt -f 20 nix develop --command cargo run --release -p dj-live-probe -- \
  --file "$HOME/Музыка/Плов и Кодецы.mp3" --seconds 900 --loop-seconds 2 \
  --out docs/qa/evidence/A05/rt-fifo.json --progress-seconds 60
```

`chrt` по-прежнему можно использовать для разовой проверки (он ставит политику всему процессу
и наследуется всеми потоками), но для разделения уровней он **не нужен и нежелателен**: движок
сам поднимает только поток колбэка через `sched_setscheduler` и опускает остальные потоки до
`realtime.engine_priority`. Достаточно, чтобы у пользователя был лимит `rtprio` из модуля.

### Альтернатива: системный юнит

Приложение ставится системным юнитом (root ставит, пользователь только запускает):

```ini
[Service]
User=andy
# 20–30 хватает: выше 50 бессмысленно и вредно для системных задач
CPUSchedulingPolicy=fifo
CPUSchedulingPriority=20
```

Это предпочтительный путь для упаковки в дистрибутиве: привилегия нужна один раз при установке, а
не при каждом запуске.

### Что именно делает модуль

- `imports = [ ... ]` — только делает доступной опцию `services.dj-audio-rt`. Сам по себе ничего не
  меняет.
- `services.dj-audio-rt.enable = true;` — добавляет в `security.pam.loginLimits` две записи для
  группы `@audio` (`rtprio <приоритет>`, `memlock unlimited`) и включает `security.rtkit` через
  `mkDefault`, то есть не перебивает уже заданное значение.
- `users.users.<имя>.extraGroups = [ "audio" ];` — нужен только тем, кого в группе `audio` ещё нет.
  Если пользователь уже в ней, строку можно не писать.

Лимиты PAM применяются **при входе в систему**, а не к текущей сессии: после `nixos-rebuild switch`
нужно выйти и войти заново, иначе `ulimit -r` в старом терминале останется `0`.

### Проверка без правки конфигурации (разово, через root)

Если менять систему не хочется, RT можно проверить сразу — root создаёт transient-сервис, который
сам ставит политику и работает от имени пользователя:

```
sudo systemd-run --pipe --wait --uid=andy --gid=andy \
  -p CPUSchedulingPolicy=fifo -p CPUSchedulingPriority=20 -- \
  nix develop --command cargo run --release -p dj-live-probe -- \
    --file "/home/andy/Музыка/Плов и Кодецы.mp3" --seconds 900 --loop-seconds 2 \
    --out /home/andy/projects/RUST/Hauler-DJ-Platform/docs/qa/evidence/A05/ab-rt.json
```

Это проверка, а не поставка: привилегия нужна на каждый запуск, поэтому в продукте приоритет даёт
упаковка.

### Проверка

В отчёте должно быть `thread_scheduling.policy = "fifo"` и `realtime.ok = true`. Если там `other`
при настроенном юните — значит приоритет не применился (см. предупреждение выше), и это видно по
`realtime.advice`, а не по слуху.

## Что делает приложение

- применяет `realtime.engine_priority` к основному потоку движка до создания рабочих потоков
  (рабочие наследуют nice/класс процесса);
- на первом блоке колбэка запрашивает RT для потока аудио (`realtime.priority`), а при отказе
  возвращает ему normal-приоритет;
- после первых колбэков проверяет результат: при `realtime.require = true` и отказе запуск
  прекращается, иначе пишется предупреждение в stderr и журнал;
- читает политику потока колбэка из procfs (Linux) и кладёт в отчёт (`thread_scheduling`);
- выводит вердикт `realtime` (`true`/`false`) и, если `false`, — текст с указанием, что именно
  нужно поправить.

## Windows и macOS

- Windows: `realtime.priority` отображается на `AvSetMmThreadCharacteristics("Pro Audio")` и
  `AvSetMmThreadPriority`: 1–19 — normal, 20–49 — high, 50+ — critical. Остальные потоки движка
  и UI получают класс процесса (`SetPriorityClass`): `realtime.engine_priority` и
  `realtime.ui_priority` — это `idle`/`below_normal`/`normal`/`above_normal`/`high`.
- macOS: аудиопоток получает `thread_policy_set` с `THREAD_TIME_CONSTRAINT_POLICY` (10 мс период,
  1 мс вычисление, 5 мс ограничение); числовой `realtime.priority` там проверяется на диапазон
  1–95, но шкалы FIFO в Mach нет. Остальные потоки движка и UI получают nice из уровней
  (`19/10/0/-5/-10`), как на Linux.
- Проверка через procfs остаётся Linux-специфичной; на Windows/macOS результат применения
  приоритета аудио известен из ответа ОС-вызова, и движок использует именно его для
  `realtime.require`. Отчёт `dj-live-probe` на этих платформах по-прежнему может показывать
  `policy = "unknown"` — это ограничение диагностики, а не применения настроек.

## Чего приложение не обещает

Ноль xrun'ов на произвольной машине. Вердикт DJP-NFR-004 относится к зафиксированному стенду
(CPU, governor, kernel, audio server, устройство, нагрузка) и выносится по счётчику xrun, который
ещё предстоит сделать: сейчас мы считаем только свою сторону и провал устройства не увидим.
