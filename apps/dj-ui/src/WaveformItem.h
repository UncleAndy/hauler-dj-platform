// The waveform strip as a QML item, painted in C++ (A07, DJP-UI-004).
//
// QML asks for a repaint by changing a property; the drawing itself never crosses into JavaScript, so
// a fast scroll stays at the display's frame rate.

#pragma once

#include <QColor>
#include <QImage>
#include <QPointer>
#include <QQuickPaintedItem>
#include "WaveformPainter.h"

#include <QVariantList>

class Waveform;

class WaveformItem : public QQuickPaintedItem
{
    Q_OBJECT
    Q_PROPERTY(Waveform *waveform READ waveform WRITE setWaveform NOTIFY appearanceChanged)
    Q_PROPERTY(double windowStart READ windowStart WRITE setWindowStart NOTIFY appearanceChanged)
    Q_PROPERTY(double span READ span WRITE setSpan NOTIFY appearanceChanged)
    Q_PROPERTY(double playheadRatio READ playheadRatio WRITE setPlayheadRatio NOTIFY appearanceChanged)
    // Where the virtual play head of slip stands, as a fraction of the track; negative when slip is off.
    Q_PROPERTY(double slipRatio READ slipRatio WRITE setSlipRatio NOTIFY appearanceChanged)
    Q_PROPERTY(QVariantList cues READ cues WRITE setCues NOTIFY appearanceChanged)
    Q_PROPERTY(bool hasLoop READ hasLoop WRITE setHasLoop NOTIFY appearanceChanged)
    Q_PROPERTY(double loopFrom READ loopFrom WRITE setLoopFrom NOTIFY appearanceChanged)
    Q_PROPERTY(double loopTo READ loopTo WRITE setLoopTo NOTIFY appearanceChanged)
    Q_PROPERTY(bool loopActive READ loopActive WRITE setLoopActive NOTIFY appearanceChanged)
    Q_PROPERTY(double pendingFrom READ pendingFrom WRITE setPendingFrom NOTIFY appearanceChanged)
    Q_PROPERTY(QVariantList padLoops READ padLoops WRITE setPadLoops NOTIFY appearanceChanged)
    // The grid: one entry per beat as {ratio, bar}, and one per anchor where the tempo changes.
    Q_PROPERTY(QVariantList beats READ beats WRITE setBeats NOTIFY appearanceChanged)
    Q_PROPERTY(QVariantList gridAnchors READ gridAnchors WRITE setGridAnchors NOTIFY appearanceChanged)
    // What the last paint actually put on the strip: the check reads these instead of trusting the
    // numbers it handed in.
    Q_PROPERTY(int drawnBeats READ drawnBeats NOTIFY appearanceChanged)
    Q_PROPERTY(int drawnBars READ drawnBars NOTIFY appearanceChanged)
    Q_PROPERTY(int drawnSquares READ drawnSquares NOTIFY appearanceChanged)
    Q_PROPERTY(double firstSquare READ firstSquare NOTIFY appearanceChanged)
    Q_PROPERTY(int drawnSlip READ drawnSlip NOTIFY appearanceChanged)
    Q_PROPERTY(int drawnAnchors READ drawnAnchors NOTIFY appearanceChanged)
    // Sub-pixel scrolling: the strip may sit between two pixels, so the picture slides instead of
    // stepping. Both switches are Settings rows (layout.json), and both default to on: a bar chart that
    // jumps a whole pixel is a bar chart the DJ reads as "the waveform is stuttering".
    Q_PROPERTY(bool smoothScroll READ smoothScroll WRITE setSmoothScroll NOTIFY appearanceChanged)
    // Bilinear filtering of that displacement. Off, the picture still moves by fractions of a pixel but
    // lands on the nearest whole one — crisp bars, stepped movement; on, the two neighbouring columns are
    // mixed and the movement reads as continuous.
    Q_PROPERTY(bool smoothFilter READ smoothFilter WRITE setSmoothFilter NOTIFY appearanceChanged)
    // What the last paint did: the fraction of a pixel the picture was displaced by, and whether the blit
    // sampled between pixels. The check measures the picture through these instead of trusting the numbers
    // it handed in — the switches can be on and the frame still whole-pixel. 
    Q_PROPERTY(double paintedFraction READ paintedFraction NOTIFY appearanceChanged)
    Q_PROPERTY(int paintedFiltered READ paintedFiltered NOTIFY appearanceChanged)
    // How many times the strip has painted: the filter costs a pass over the body, and a pass that eats frames is
    // a pass the DJ sees as stutter — the count is the only way to say whether it does.
    Q_PROPERTY(int paintedFrames READ paintedFrames NOTIFY appearanceChanged)
    Q_PROPERTY(double beatSpacing READ beatSpacing NOTIFY appearanceChanged)
    Q_PROPERTY(bool coloured READ coloured WRITE setColoured NOTIFY appearanceChanged)
    Q_PROPERTY(int barWidth READ barWidth WRITE setBarWidth NOTIFY appearanceChanged)
    Q_PROPERTY(int barGap READ barGap WRITE setBarGap NOTIFY appearanceChanged)
    Q_PROPERTY(int markFont READ markFont WRITE setMarkFont NOTIFY appearanceChanged)
    Q_PROPERTY(QColor background READ background WRITE setBackground NOTIFY appearanceChanged)
    Q_PROPERTY(QColor outside READ outside WRITE setOutside NOTIFY appearanceChanged)
    Q_PROPERTY(QColor flat READ flat WRITE setFlat NOTIFY appearanceChanged)
    Q_PROPERTY(QColor border READ border WRITE setBorder NOTIFY appearanceChanged)
    Q_PROPERTY(QColor accent READ accent WRITE setAccent NOTIFY appearanceChanged)
    Q_PROPERTY(QColor marker READ marker WRITE setMarker NOTIFY appearanceChanged)
    Q_PROPERTY(QColor playhead READ playhead WRITE setPlayhead NOTIFY appearanceChanged)

public:
    explicit WaveformItem(QQuickItem *parent = nullptr);

    void paint(QPainter *painter) override;

    Waveform *waveform() const { return m_waveform.data(); }
    void setWaveform(Waveform *waveform);

    double windowStart() const { return m_windowStart; }
    void setWindowStart(double value);
    double span() const { return m_span; }
    void setSpan(double value);
    double playheadRatio() const { return m_playheadRatio; }
    void setPlayheadRatio(double value);
    double slipRatio() const { return m_slipRatio; }
    void setSlipRatio(double value);
    QVariantList cues() const { return m_cues; }
    void setCues(const QVariantList &value);
    bool hasLoop() const { return m_hasLoop; }
    void setHasLoop(bool value);
    double loopFrom() const { return m_loopFrom; }
    void setLoopFrom(double value);
    double loopTo() const { return m_loopTo; }
    bool loopActive() const { return m_loopActive; }
    double pendingFrom() const { return m_pendingFrom; }
    void setLoopActive(bool value);
    void setPendingFrom(double value);
    QVariantList padLoops() const { return m_padLoopsRaw; }
    void setPadLoops(const QVariantList &value);
    QVariantList beats() const { return m_beatsRaw; }
    void setBeats(const QVariantList &value);
    QVariantList gridAnchors() const { return m_anchorsRaw; }
    void setGridAnchors(const QVariantList &value);
    bool smoothScroll() const { return m_smoothScroll; }
    void setSmoothScroll(bool value);
    bool smoothFilter() const { return m_smoothFilter; }
    void setSmoothFilter(bool value);
    double paintedFraction() const { return m_paintedFraction; }
    int paintedFiltered() const { return m_paintedFiltered; }
    int paintedFrames() const { return m_paintedFrames; }
    int drawnBeats() const { return m_stats.beats; }
    int drawnBars() const { return m_stats.bars; }
    int drawnSquares() const { return m_stats.squares; }
    double firstSquare() const { return m_stats.firstSquare; }
    int drawnSlip() const { return m_stats.slip; }
    int drawnAnchors() const { return m_stats.anchors; }
    double beatSpacing() const { return m_stats.beatSpacing; }
    void setLoopTo(double value);
    bool coloured() const { return m_coloured; }
    void setColoured(bool value);
    int barWidth() const { return m_barWidth; }
    void setBarWidth(int value);
    int barGap() const { return m_barGap; }
    int markFont() const { return m_markFont; }
    void setMarkFont(int value);
    void setBarGap(int value);
    QColor background() const { return m_background; }
    void setBackground(const QColor &value);
    QColor outside() const { return m_outside; }
    void setOutside(const QColor &value);
    QColor flat() const { return m_flat; }
    void setFlat(const QColor &value);
    QColor border() const { return m_border; }
    void setBorder(const QColor &value);
    QColor accent() const { return m_accent; }
    void setAccent(const QColor &value);
    QColor marker() const { return m_marker; }
    void setMarker(const QColor &value);
    QColor playhead() const { return m_playhead; }
    void setPlayhead(const QColor &value);

signals:
    void appearanceChanged();

private:
    // QPointer, not a raw pointer: the envelope is a QML object of the deck panel and may be destroyed
    // before this item. A raw pointer here turns a shutdown into a heap corruption report.
    QPointer<Waveform> m_waveform;
    /// The body of a sub-pixel frame, reused: a fresh image per frame is six hundred kilobytes of
    /// allocation at sixty frames a second, and it is thrown away before it is ever read twice.
    QImage m_scratch;
    bool m_smoothScroll = true;
    bool m_smoothFilter = true;
    double m_paintedFraction = 0.0;
    int m_paintedFiltered = 0;
    int m_paintedFrames = 0;
    double m_windowStart = 0.0;
    double m_span = 1.0;
    double m_playheadRatio = 0.0;
    /// Where the virtual play head of slip stands, as a fraction of the track; negative means none.
    double m_slipRatio = -1.0;
    QVariantList m_cues;
    bool m_hasLoop = false;
    double m_loopFrom = 0.0;
    double m_loopTo = 0.0;
    bool m_loopActive = true;
    double m_pendingFrom = -1.0;
    QVariantList m_padLoopsRaw;
    QList<LoopMark> m_padLoops;
    QVariantList m_beatsRaw;
    QList<BeatMark> m_beats;
    QVariantList m_anchorsRaw;
    QList<double> m_anchors;
    WaveformStats m_stats;
    bool m_coloured = true;
    int m_barWidth = 2;
    int m_barGap = 0;
    int m_markFont = 9;
    QColor m_background;
    QColor m_outside;
    QColor m_flat;
    QColor m_border;
    QColor m_accent;
    QColor m_marker;
    QColor m_playhead;
};
