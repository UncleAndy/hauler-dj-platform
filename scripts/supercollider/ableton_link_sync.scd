// ableton_link_synk.scd
(
    // 1. Инициализация Ableton Link (120 BPM по умолчанию)
    ~link = LinkClock.new(2).latency_(Server.default.latency);
    
    // 2. Подписка на сетевые события
    ~controller = SimpleController(~link)
        .put(\numPeers, { ("[SC] Peers: " ++ ~link.numPeers).postln })
        .put(\tempo, { ("[SC] Tempo: " ++ (~link.tempo * 60).round(0.01) ++ " BPM").postln })
        .put(\linkStart, { "[SC] Transport: START".postln })
        .put(\linkStop, { "[SC] Transport: STOP".postln });
    
    // 3. Запуск аудиосервера и звукового клика (метронома)
    s.waitForBoot {
        SynthDef(\linkClick, { |freq = 880|
            var env = EnvGen.ar(Env.perc(0.001, 0.05), doneAction: 2);
            Out.ar(0, SinOsc.ar(freq, 0, env * 0.3) ! 2);
        }).add;
    
        s.sync;
    
        "[SC] Audio server ready. Waiting for Ableton Link peers...".postln;
    
        // Метроном с выводом каждой доли в консоль
        ~metronome = Routine({
            loop {
                var beatInBar = ~link.beatInBar.round;
                var freq = if (beatInBar == 0) { 1320 } { 880 };
                
                ("[SC] Beat: " ++ ~link.beats.round(0.01) ++ " | Bar phase: " ++ beatInBar).postln;
                Synth(\linkClick, [\freq, freq]);
                1.0.wait;
            }
        }).play(~link, quant: 4);
    };
)
