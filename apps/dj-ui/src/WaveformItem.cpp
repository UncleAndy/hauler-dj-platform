#include "WaveformItem.h"

#include "Waveform.h"
#include "WaveformPainter.h"

#include <QPainter>

#include <algorithm>

WaveformItem::WaveformItem(QQuickItem *parent)
    : QQuickPaintedItem(parent)
{
    setAntialiasing(false);
    setOpaquePainting(true);
}

void WaveformItem::paint(QPainter *painter)
{
    // The envelope is a QML object of the deck panel: it can be destroyed before this item, and a raw
    // pointer here would paint through freed memory at shutdown.
    if (m_waveform.isNull()) {
        return;
    }
    WaveformStyle style;
    style.coloured = m_coloured;
    style.barWidth = m_barWidth;
    style.barGap = m_barGap;
    style.markFont = m_markFont;
    style.background = m_background;
    style.outside = m_outside;
    style.flat = m_flat;
    style.border = m_border;
    style.accent = m_accent;
    style.marker = m_marker;
    style.playhead = m_playhead;

    // Each mark arrives as {ratio, color, label}: the strip paints in fractions, and the conversion
    // from the pad's frame belongs to whoever knows the track's length (the QML side).
    QList<CueMark> cues;
    cues.reserve(m_cues.size());
    for (const QVariant &entry : m_cues) {
        const QVariantMap map = entry.toMap();
        const double ratio = map.value(QStringLiteral("ratio")).toDouble();
        if (!(ratio >= 0.0) || ratio > 1.0) {
            continue;
        }
        CueMark mark;
        mark.ratio = ratio;
        mark.color = QColor(map.value(QStringLiteral("color")).toString());
        mark.label = map.value(QStringLiteral("label")).toString();
        mark.labelShift = map.value(QStringLiteral("shift"), 3).toInt();
        cues.append(mark);
    }

    // The grid arrives as {ratio, bar}: the fractions belong to the side that knows the track's length,
    // the painting belongs here, and neither has to know the other's arithmetic.
    QList<BeatMark> beats;
    beats.reserve(m_beats.size());
    for (const BeatMark &mark : m_beats) {
        if (mark.ratio >= 0.0 && mark.ratio <= 1.0) {
            beats.append(mark);
        }
    }

    const int stripWidth = int(std::lround(width()));
    const int stripHeight = int(std::lround(height()));
    if (stripWidth <= 0 || stripHeight <= 0) {
        return;
    }
    const QRect area(0, 0, stripWidth, stripHeight);
    ++m_paintedFrames;

    // Where the window stands between two pixels. `windowStart` is a fraction of the track and the strip
    // is `stripWidth` pixels wide, so the track's start sits at -windowStart/span · width; the part of that
    // below a whole pixel is exactly how far the picture has to be moved off the pixel grid.
    double fraction = 0.0;
    if (m_smoothScroll && m_span > 0.0) {
        const double position = (-m_windowStart / m_span) * double(stripWidth);
        fraction = position - std::floor(position);
        // A ten-thousandth of a pixel is not a movement, and a blit that rounds to zero would only cost
        // the copy of the frame.
        if (fraction < 1.0e-4 || fraction > 1.0 - 1.0e-4) {
            fraction = 0.0;
        }
    }
    m_paintedFraction = fraction;
    // Whether the blit samples between the two columns it straddles. One switch decides where the picture
    // stands, the other how it is read there — they are two different things, and a check that cannot tell
    // them apart is measuring one switch twice.
    m_paintedFiltered = (fraction > 0.0 && m_smoothFilter) ? 1 : 0;

    if (fraction <= 0.0) {
        // Whole pixels: the picture is drawn the way it always was, one pass, and the bill for the filter
        // is not paid on the frames that do not need it.
        m_stats = paintWaveform(*painter, *m_waveform, style, area, m_windowStart, m_span,
                                m_playheadRatio, m_slipRatio, cues, m_padLoops, m_hasLoop, m_loopFrom,
                                m_loopTo, m_loopActive, m_pendingFrom, beats, m_anchors,
                                WaveformLayer::Everything);
        return;
    }

    // Two columns of slack on the right: the picture is read a fraction of a pixel in, so the column the last
    // screen pixel takes half of its colour from has to exist.
    const double ratio = painter->device() != nullptr ? painter->device()->devicePixelRatioF() : 1.0;
    const int deviceWidth = int(std::lround(double(stripWidth) * ratio));
    const int deviceHeight = int(std::lround(double(stripHeight) * ratio));
    const QSize wanted(deviceWidth + 2, deviceHeight);
    if (m_scratch.size() != wanted) {
        m_scratch = QImage(wanted, QImage::Format_ARGB32_Premultiplied);
    }
    m_scratch.fill(Qt::transparent);
    {
        QPainter body(&m_scratch);
        body.setRenderHint(QPainter::Antialiasing, false);
        // Drawn at the ratio the screen asks for, so a high-density display gets a picture built from its own
        // pixels rather than an upscaled one.
        body.scale(ratio, ratio);
        // The window the body is built from is the visible one slid back by the fraction, so that after the
        // displacement every ratio lands exactly where the strip's own clock says it is: the picture is not
        // merely blurred into place, it is in its place.
        const double builtFrom = m_windowStart - fraction * m_span / double(stripWidth);
        paintWaveform(body, *m_waveform, style, QRect(0, 0, stripWidth + 2, stripHeight), builtFrom, m_span,
                      m_playheadRatio, m_slipRatio, cues, m_padLoops, m_hasLoop, m_loopFrom, m_loopTo,
                      m_loopActive, m_pendingFrom, beats, m_anchors, WaveformLayer::Body);
    }

    painter->save();
    painter->setClipRect(area);
    if (m_smoothFilter) {
        // Bilinear along x, done here rather than asked of the engine. A one-pixel translation is the case the
        // raster engine answers with a straight copy — `SmoothPixmapTransform` or not, it rounds the offset to a
        // whole pixel — so the mixing is explicit: each column is a share of the column to its left and the one to
        // its right, and a column whose neighbours are alike costs nothing.
        const int weight = int(std::min(0.9999, std::max(0.0, fraction)) * 256.0);
        const int other = 256 - weight;
        for (int y = 0; y < deviceHeight; ++y) {
            // In place: a column is written after it has been read, and the neighbour it needs is the one to its
            // right, which is not written yet. A second image would double the memory traffic of every frame for
            // the same result.
            QRgb* row = reinterpret_cast<QRgb*>(m_scratch.scanLine(y));
            for (int x = 0; x < deviceWidth; ++x) {
                const QRgb left = row[x];
                const QRgb right = row[x + 1];
                if (left == right) {
                    continue;
                }
                const int alpha = (((left >> 24) & 0xff) * other + ((right >> 24) & 0xff) * weight) >> 8;
                const int red = (((left >> 16) & 0xff) * other + ((right >> 16) & 0xff) * weight) >> 8;
                const int green = (((left >> 8) & 0xff) * other + ((right >> 8) & 0xff) * weight) >> 8;
                const int blue = ((left & 0xff) * other + (right & 0xff) * weight) >> 8;
                row[x] = (alpha << 24) | (red << 16) | (green << 8) | blue;
            }
        }
        painter->drawImage(QPoint(0, 0), m_scratch);
    } else {
        // No filter: the picture lands on the nearest whole pixel. Crisp bars, and the movement steps — which is
        // exactly what the switch says it will do.
        painter->drawImage(QPoint(fraction >= 0.5 ? -1 : 0, 0), m_scratch);
    }
    m_stats = paintWaveform(*painter, *m_waveform, style, area, m_windowStart, m_span, m_playheadRatio,
                            m_slipRatio, cues, m_padLoops, m_hasLoop, m_loopFrom, m_loopTo, m_loopActive,
                            m_pendingFrom, beats, m_anchors, WaveformLayer::Marks);
    painter->restore();
}

void WaveformItem::setSmoothScroll(bool value)
{
    if (m_smoothScroll == value) {
        return;
    }
    m_smoothScroll = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setSmoothFilter(bool value)
{
    if (m_smoothFilter == value) {
        return;
    }
    m_smoothFilter = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setWaveform(Waveform *waveform)
{
    if (m_waveform == waveform) {
        return;
    }
    if (!m_waveform.isNull()) {
        disconnect(m_waveform, nullptr, this, nullptr);
    }
    m_waveform = waveform;
    if (!m_waveform.isNull()) {
        // A new envelope, or a new one loaded into the same object, repaints: this is how the
        // waveform appears after a track is loaded.
        connect(m_waveform, &Waveform::changed, this, [this] { update(); });
    }
    update();
    emit appearanceChanged();
}

void WaveformItem::setWindowStart(double value)
{
    if (qFuzzyCompare(m_windowStart, value)) {
        return;
    }
    m_windowStart = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setSpan(double value)
{
    if (qFuzzyCompare(m_span, value)) {
        return;
    }
    m_span = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setPlayheadRatio(double value)
{
    if (qFuzzyCompare(m_playheadRatio, value)) {
        return;
    }
    m_playheadRatio = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setSlipRatio(double value)
{
    if (qFuzzyCompare(m_slipRatio, value)) {
        return;
    }
    m_slipRatio = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setCues(const QVariantList &value)
{
    m_cues = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setHasLoop(bool value)
{
    if (m_hasLoop == value) {
        return;
    }
    m_hasLoop = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setLoopFrom(double value)
{
    if (qFuzzyCompare(m_loopFrom, value)) {
        return;
    }
    m_loopFrom = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setLoopActive(bool value)
{
    if (m_loopActive == value) {
        return;
    }
    m_loopActive = value;
    QQuickPaintedItem::update();
    emit appearanceChanged();
}

void WaveformItem::setPadLoops(const QVariantList &value)
{
    if (m_padLoopsRaw == value) {
        return;
    }
    m_padLoopsRaw = value;
    m_padLoops.clear();
    m_padLoops.reserve(value.size());
    for (const QVariant &entry : value) {
        const QVariantMap map = entry.toMap();
        LoopMark mark;
        mark.from = map.value(QStringLiteral("from"), -1.0).toDouble();
        mark.to = map.value(QStringLiteral("to"), -1.0).toDouble();
        mark.active = map.value(QStringLiteral("active"), false).toBool();
        m_padLoops.append(mark);
    }
    QQuickPaintedItem::update();
    emit appearanceChanged();
}

void WaveformItem::setBeats(const QVariantList &value)
{
    if (m_beatsRaw == value) {
        return;
    }
    m_beatsRaw = value;
    m_beats.clear();
    m_beats.reserve(value.size());
    for (const QVariant &entry : value) {
        const QVariantMap map = entry.toMap();
        BeatMark mark;
        mark.ratio = map.value(QStringLiteral("ratio"), -1.0).toDouble();
        mark.bar = map.value(QStringLiteral("bar"), false).toBool();
        mark.square = map.value(QStringLiteral("square"), false).toBool();
        m_beats.append(mark);
    }
    QQuickPaintedItem::update();
    emit appearanceChanged();
}

void WaveformItem::setGridAnchors(const QVariantList &value)
{
    if (m_anchorsRaw == value) {
        return;
    }
    m_anchorsRaw = value;
    m_anchors.clear();
    m_anchors.reserve(value.size());
    for (const QVariant &entry : value) {
        m_anchors.append(entry.toDouble());
    }
    QQuickPaintedItem::update();
    emit appearanceChanged();
}

void WaveformItem::setPendingFrom(double value)
{
    if (qFuzzyCompare(m_pendingFrom, value)) {
        return;
    }
    m_pendingFrom = value;
    QQuickPaintedItem::update();
    emit appearanceChanged();
}

void WaveformItem::setLoopTo(double value)
{
    if (qFuzzyCompare(m_loopTo, value)) {
        return;
    }
    m_loopTo = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setColoured(bool value)
{
    if (m_coloured == value) {
        return;
    }
    m_coloured = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setBarWidth(int value)
{
    if (m_barWidth == value) {
        return;
    }
    m_barWidth = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setBarGap(int value)
{
    if (m_barGap == value) {
        return;
    }
    m_barGap = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setBackground(const QColor &value)
{
    m_background = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setOutside(const QColor &value)
{
    m_outside = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setFlat(const QColor &value)
{
    m_flat = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setBorder(const QColor &value)
{
    m_border = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setAccent(const QColor &value)
{
    m_accent = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setMarker(const QColor &value)
{
    m_marker = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setPlayhead(const QColor &value)
{
    m_playhead = value;
    update();
    emit appearanceChanged();
}

void WaveformItem::setMarkFont(int value)
{
    if (m_markFont == value) {
        return;
    }
    m_markFont = value;
    update();
}
