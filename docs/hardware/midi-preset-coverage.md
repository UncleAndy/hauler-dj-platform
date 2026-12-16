# Покрытие MIDI-пресетов Mixxx: разбор ламп и индикаторов

Отчёт по полному проходу `tmp/mixxx/res/controllers` (144 `*.midi.xml`, 123 `*-scripts.js`).
Генератор: `scripts/make-midi-profiles.py`; факты профиля — `crates/dj-profiles/src/midi_builtin.rs`.

## Итог

- XML-пресетов: **144**; готовых раскладок: **132** (12 script-only/пустых без раскладки).
- В готовых раскладках: **4778 строк привязок/настроек** (**4717 входов + 61 пара 14-bit**) и **1256 строк ламп/палитр/значений** (849 правил из XML, 110 из статических callback JS, 52 ручных правила LPD8/DDJ-200, 144 строки палитр в 8 профилях, 100 value-ламп, 1 refresh_ms; 324 дубля и 280 mixed on/off пропущено).
- Лампы есть у **58 из 132** профилей; у **74** готовых профилей ламп нет.
- Расширен словарь событий ламп: добавлены `loaded_a..d`, `hotcue_1_a..hotcue_8_d`; `cue_indicator` сведён к `paused_x`, `track_loaded` — к `loaded_x`; `hotcue_N_enabled/status` — к `hotcue_N_x`; `play_indicator/play` — `playing_x`.

## XML `<outputs>`: куда ушли 2318 записей

| Категория | Записей | Что с ними |
| --- | ---: | --- |
| Состояния вне нашего `Event` | 1163 | не выражаются: VU, keylock, фильтры, FX/effect rack, сэмплеры, `cue_default`, группы EffectUnit и т.п. |
| Стандартные 127/0 | 755 | сопоставлены (`Note/CC`, канал 1…16) |
| Нестандартные `on`/`off` | 392 | 112 выражены палитрой в 7 профилях (все выходы профиля согласны), 280 пропущены (разные значения у разных ламп/профилей) |
| `status 0x80` (Note Off) | 8 | не отправляем как LED-включение, пропущены |

Палитра XML-профилей (7 профилей) задаёт `midi.lights.colours.yellow/red/off` значениями `value:…`; если у профиля все принятые выходы имеют одну пару `on/off` (включая инвертированные 0/127), она переносится точно. Если значения разные, не угадываем — берём только стандартные 127/0. У `Akai_LPD8` палитра ручная на 18 имён (все включённые — `value:1`, `off` — `value:0`), потому что его LED включаются значением 1, а не 127.

## JS Mixxx: что прочитано и что осталось

- 123 JS-файла; 93 вызывают `midi.sendShortMsg` (2327 вызовов после снятия комментариев); 142 вызова SysEx; 16 файлов с цветами/velocity.
- Взято: **110** статических правил из `engine.connectControl`/`makeConnection` с callback-ом, содержащим буквальный `midi.sendShortMsg(status, control, …)` и состояние из нашего `Event`.
- Вручную по фактам поведения: **52** правила — 28 для `Akai_LPD8` (hotcue 1–6 на деках A–D и `loop_enabled` на `cc.1`; палитра 18 цветов, все включённые — `value:1`, `off` — `value:0`) и 24 для `Pioneer_DDJ_200` (play/cue/sync/PFL и 8 hotcue-падов на деку). Банки hotcue 2–5 и `beatloop_N_enabled` в словарь событий не входят и не угадываются.
- Не взято (не копируем и не угадываем): динамические `lightLED(status,ctrl,state)`/таблицы, цветовые сдвиги (Xone K2 `control+36`, `colorCode` Launchpad), банки/страницы, таймеры мигания, SysEx-RGB (Launchpad MK2/Pro), логика вне `connectControl` (input/timer), скриптовые цвета.

## 12 пресетов без готовой раскладки

- `Behringer BCR2000.midi.xml` — Behringer BCR2000
- `Behringer DDM4000.midi.xml` — Behringer DDM4000
- `DJ TechTools MIDI Fighter Spectra.midi.xml` — DJ TechTools MIDI Fighter Spectra
- `DJ-Tech Kontrol One.midi.xml` — DJ-Tech Kontrol One
- `Midi_for_light.midi.xml` — MIDI for light
- `Novation Launchpad MK2.midi.xml` — Novation Launchpad MK2
- `Novation Launchpad Mini MK3.midi.xml` — Novation Launchpad Mini MK3
- `Novation Launchpad.midi.xml` — Novation Launchpad
- `Novation-Launchpad-Mini.midi.xml` — Novation Launchpad Mini
- `Stanton SCS.3d Alternate.midi.xml` — Stanton SCS.3d (alternate)
- `Stanton SCS.3m.midi.xml` — Stanton SCS.3m
- `Vestax VCI-100-hile.midi.xml` — Vestax VCI-100 Hile Mod

## Профили с лампами (58):

- `Akai_LPD8` — 28 правил, palette 18
- `American_Audio_VMS2` — 16 правил
- `American_Audio_VMS4_4_1` — 30 правил
- `Behringer_BCD2000` — 6 правил
- `Behringer_BCD3000` — 6 правил
- `Behringer_BCD3000_Advanced` — 6 правил
- `Behringer_CMD_Micro` — 6 правил, palette 18
- `Behringer_CMD_STUDIO_4a` — 56 правил, palette 18
- `DJ_Tech_CDJ_101` — 2 правил
- `DJ_Tech_MIX_101` — 4 правил
- `DJ_Tech_Mixer_One` — 4 правил
- `Denon_MC4000` — 10 правил
- `Gemini_CDMP_7000_L` — 1 правил
- `Gemini_CDMP_7000_R` — 1 правил
- `Hercules_DJControl_Compact` — 31 правил
- `Hercules_DJControl_Inpulse_200` — 16 правил
- `Hercules_DJControl_Inpulse_300` — 14 правил
- `Hercules_DJControl_Inpulse_500` — 8 правил
- `Hercules_DJControl_Jogvision` — 14 правил
- `Hercules_DJControl_MIX` — 18 правил
- `Hercules_DJControl_Starlight` — 18 правил
- `Hercules_DJ_Console_4_Mx` — 12 правил
- `Hercules_DJ_Console_MK4` — 12 правил
- `Hercules_DJ_Console_Mk2` — 2 правил
- `Hercules_DJ_Console_RMX` — 4 правил
- `Hercules_DJ_Console_RMX2` — 22 правил
- `Hercules_DJ_Console_RMX_Advanced` — 4 правил
- `Hercules_DJ_Control_AIR` — 6 правил
- `Hercules_DJ_Control_Instinct` — 16 правил
- `Hercules_DJ_Control_Steel` — 2 правил
- `Ion_Discover_DJ_Pro` — 6 правил, palette 18
- `Korg_KAOSS_DJ` — 16 правил, palette 18
- `MixVibes_U_Mix_Control_Pro_2` — 10 правил
- `Mixman_DM2_Linux` — 2 правил
- `Numark_MIXTRACK` — 4 правил, palette 18
- `Numark_MixTrack_Pro_II` — 16 правил, palette 18
- `Numark_Mixstream_Pro` — 8 правил, palette 18
- `Numark_Mixtrack_Platinum` — 4 правил
- `Numark_NS4FX` — 6 правил
- `Numark_NS7` — 4 правил
- `Numark_V7` — 80 правил
- `Numark_iDJ_Live_II` — 4 правил
- `Pioneer_DDJ_200` — 24 правил
- `Pioneer_DDJ_400` — 64 правил
- `Pioneer_DDJ_FLX4` — 64 правил
- `Reloop_Beatmix_2_4_MK2` — 32 правил
- `Reloop_Digital_Jockey_2_Controller` — 8 правил
- `Reloop_Digital_Jockey_2_Interface_Edition` — 4 правил
- `Reloop_Jockey_3_ME` — 48 правил
- `Reloop_Terminal_Mix_2_4` — 72 правил
- `Stanton_DJC_4` — 40 правил
- `Vestax_Spin` — 6 правил
- `Vestax_Typhoon` — 10 правил
- `Vestax_Typhoon_Enhanced` — 10 правил
- `Vestax_VCI_100MKII` — 32 правил
- `Vestax_VCI_300` — 22 правил
- `Vestax_VCI_400` — 36 правил
- `Yaeltex_MiniMixxx` — 4 правил

## Готовые профили без ламп (74):

`Akai_MPD24`, `Allen_and_Heath_Xone_K1_K2_K3`, `American_Audio_Radius_2000_CH1`, `American_Audio_Radius_2000_CH2`, `Arturia_KeyLab_Mk_1`, `Behringer_CMD_MM_1`, `DJ_TechTools_MIDI_Fighter`, `DJ_TechTools_MIDI_Fighter_Twister`, `DJ_Tech_DJM_101`, `DJ_Tech_i_Mix_Reload`, `Denon_DN_SC2000`, `Denon_HS5500`, `Denon_MC3000_v0_995`, `Denon_MC6000MK2`, `Denon_MC7000`, `Electrix_Tweaker`, `Evolution_X_Session`, `FaderFox_DJ2`, `Gemini_FirstMix`, `Hercules_DJ_Console_Mac_Edition`, `Hercules_DJ_Control_MP3`, `Hercules_DJ_Control_MP3_e2_MP3_LE_Glow`, `Hercules_P32_DJ`, `Icon_P1_Nano_MIDI_1`, `Icon_iControls`, `Intech_TEK2`, `Ion_Discover_DJ`, `Keith_McMillen_Instruments_QuNeo`, `Kontrol_DJ_KDJ500`, `Korg_nanoKONTROL`, `Korg_nanoKONTROL2`, `Korg_nanoPAD2`, `MIDI_Keyboard`, `M_Audio_X_Session_Pro`, `M_Vave_SMC_Mixer`, `M_Vave_SMK_25_II`, `MidiTech_MidiControl`, `MixVibes_U_Mix_Control_2`, `Mixman_DM2_OS_X`, `Mixman_DM2_Windows`, `Native_Instruments_Traktor_Kontrol_X1`, `Novation_Dicer`, `Numark_DJ2GO2_Touch`, `Numark_DJ2Go`, `Numark_MixTrack_Pro`, `Numark_Mixtrack_Platinum_FX`, `Numark_Mixtrack_Pro_3`, `Numark_Mixtrack_Pro_FX`, `Numark_N4`, `Numark_NS6II`, `Numark_Omni_Control`, `Numark_Party_Mix`, `Numark_Scratch`, `Numark_Total_Control`, `Pioneer_CDJ_2000`, `Pioneer_CDJ_350_CH1`, `Pioneer_CDJ_350_CH2`, `Pioneer_CDJ_850`, `Pioneer_DDJ_SB`, `Pioneer_DDJ_SB2`, `Pioneer_DDJ_SB3`, `Pioneer_DDJ_SX`, `Reloop_Beatpad`, `Reloop_Mixage`, `Roland_DJ_505`, `Soundless_joyMIDI`, `Stanton_SCS_1d_unfinished`, `Stanton_SCS_1m`, `Stanton_SCS_3d`, `Tascam_US_428`, `TrakProDJ_iPad`, `Vestax_VCI_100`, `Vestax_VCI_100_MixVibes_3DEX_Editon`, `Wireless_DJ_App`

