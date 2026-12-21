// ableton_link_master.scd
(
    // 1. Создаем LinkClock сразу с темпом 128 BPM (128 / 60 ударов в секунду)
    ~targetBpm = 128.0;
    ~link = LinkClock.new(~targetBpm / 60).latency_(Server.default.latency);
    ~link.quantum = 4; // Размер такта 4/4
    
    // 2. Следим за подключением вашего приложения и возможным перехватом темпа
    ~controller = SimpleController(~link)
        .put(\numPeers, {
            ("[SC Master] Connected peers: " ++ ~link.numPeers).postln;
            // Принудительно подтверждаем 128 BPM при подключении нового пира
            ~link.tempo = ~targetBpm / 60;
        })
        .put(\tempo, {
            ("[SC Master] Tempo changed in session to: " ++ (~link.tempo * 60).round(0.01) ++ " BPM").postln;
        });
    
    // 3. Запускаем звук и генерацию тиков
    s.waitForBoot {
        SynthDef(\masterTick, { |freq = 880, amp = 0.3|
            var env = EnvGen.ar(Env.perc(0.001, 0.04), doneAction: 2);
            Out.ar(0, SinOsc.ar(freq, 0, env * amp) ! 2);
        }).add;
    
        s.sync;
    
        ("[SC Master] Broadcasting " ++ ~targetBpm ++ " BPM...").postln;
    
        // Цикл генерации тиков на каждую долю (1.0 beat)
        ~ticker = Routine({
            loop {
                var beatInBar = ~link.beatInBar.round;
                // Акцент на первую долю такта (1320 Гц), остальные доли — 880 Гц
                var freq = if (beatInBar == 0) { 1320 } { 880 };
    
                ("[SC Master] Tick | Beat: " ++ ~link.beats.round(0.01) ++ " | Bar phase: " ++ beatInBar).postln;
                Synth(\masterTick, [\freq, freq]);
    
                1.0.wait; // Ждем ровно 1 долю по часам Ableton Link
            }
        }).play(~link, quant: 4);
    };
)
