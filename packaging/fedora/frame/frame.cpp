#include "frame.h"
#include <KDecoration3/DecorationSettings>
#include <KDecoration3/DecorationShadow>
#include <KPluginFactory>
#include <QPainter>
#include <QPainterPath>
#include <cmath>
#include <vector>

K_PLUGIN_FACTORY_WITH_JSON(SmoothFrameFactory, "frame.json", registerPlugin<Smooth::Frame>();)

using namespace KDecoration3;

namespace Smooth
{
// In units of the screen, the same as for the panels of Smooth.
constexpr qreal Height = 38;
constexpr qreal Radius = 14;
constexpr qreal Round = 24;
constexpr qreal Edge = 9;
constexpr qreal Gap = 5;

static bool dark(const QColor &c)
{
    return c.lightnessF() < 0.5;
}
static QColor faint(const QColor &c, qreal a)
{
    QColor out = c;
    out.setAlphaF(a);
    return out;
}

Frame::Frame(QObject *parent, const QVariantList &args)
    : Decoration(parent, args)
{
}
bool Frame::whole() const
{
    return window()->isMaximized();
}
QColor Frame::back() const
{
    return window()->color(window()->isActive() ? ColorGroup::Active : ColorGroup::Inactive, ColorRole::TitleBar);
}
QColor Frame::text() const
{
    return window()->color(window()->isActive() ? ColorGroup::Active : ColorGroup::Inactive, ColorRole::Foreground);
}

bool Frame::init()
{
    const auto make = [](DecorationButtonType type, Decoration *frame, QObject *parent) -> DecorationButton * {
        return new Button(type, frame, parent);
    };
    m_left = std::make_unique<DecorationButtonGroup>(DecorationButtonGroup::Position::Left, this, make);
    m_right = std::make_unique<DecorationButtonGroup>(DecorationButtonGroup::Position::Right, this, make);

    const auto w = window();
    const auto again = [this] {
        update();
    };
    const auto shape = [this] {
        measure();
        arrange();
        update();
    };
    connect(w, &DecoratedWindow::widthChanged, this, [this] {
        measure();
        arrange();
    });
    connect(w, &DecoratedWindow::maximizedChanged, this, shape);
    connect(w, &DecoratedWindow::shadedChanged, this, shape);
    connect(w, &DecoratedWindow::captionChanged, this, again);
    connect(w, &DecoratedWindow::activeChanged, this, [this] {
        measure();
        shade();
        update();
    });
    connect(w, &DecoratedWindow::paletteChanged, this, shape);
    connect(settings().get(), &DecorationSettings::reconfigured, this, shape);
    connect(settings().get(), &DecorationSettings::fontChanged, this, again);
    connect(m_left.get(), &DecorationButtonGroup::geometryChanged, this, again);
    connect(m_right.get(), &DecorationButtonGroup::geometryChanged, this, again);
    measure();
    arrange();
    shade();
    return true;
}

void Frame::measure()
{
    const auto w = window();
    setBorders(QMarginsF(0, Height, 0, 0));
    // The edges can be taken hold of a little outside too.
    setResizeOnlyBorders(whole() ? QMarginsF() : QMarginsF(8, 0, 8, 8));
    setTitleBar(QRectF(0, 0, w->width(), Height));
    const BorderRadius r(whole() ? 0 : Radius);
    setBorderRadius(r);
    if (whole()) {
        setBorderOutline(BorderOutline());
    } else {
        const QColor rim = dark(back()) ? QColor(0xf5, 0xef, 0xe5, w->isActive() ? 46 : 30) : QColor(0x1d, 0x18, 0x12, w->isActive() ? 44 : 28);
        setBorderOutline(BorderOutline(1, rim, r));
    }
    setOpaque(whole());
}

void Frame::arrange()
{
    const qreal top = (Height - Round) / 2;
    for (auto *g : {m_left.get(), m_right.get()}) {
        for (auto *b : g->buttons()) {
            b->setGeometry(QRectF(0, 0, Round, Round));
        }
        g->setSpacing(Gap);
    }
    m_left->setPos(QPointF(Edge, top));
    m_right->setPos(QPointF(size().width() - Edge - m_right->geometry().width(), top));
}

void Frame::paint(QPainter *painter, const QRectF &area)
{
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);
    const QRectF bar(0, 0, size().width(), window()->isShaded() ? size().height() : Height);
    if (whole()) {
        painter->fillRect(bar, back());
    } else {
        // KWin only cuts the corners of the window below. Longer than the bar, so that just the upper ones are round.
        QPainterPath shape;
        shape.addRoundedRect(bar.adjusted(0, 0, 0, window()->isShaded() ? 0 : 2 * Radius), Radius, Radius);
        painter->setClipRect(bar);
        painter->fillPath(shape, back());
    }

    painter->setFont([this] {
        QFont f = settings()->font();
        f.setWeight(QFont::Medium);
        return f;
    }());
    painter->setPen(text());
    const QString name = window()->caption();
    const qreal left = m_left->buttons().isEmpty() ? Edge + 4 : m_left->geometry().right() + 8;
    const qreal right = m_right->buttons().isEmpty() ? bar.right() - Edge : m_right->geometry().left() - 8;
    const QRectF room(left, 0, std::max<qreal>(0, right - left), Height);
    const QFontMetricsF m(painter->font());
    // In the middle of the window, as long as it does not touch the buttons there.
    const qreal wide = m.horizontalAdvance(name);
    const qreal start = bar.center().x() - wide / 2;
    if (start >= room.left() && start + wide <= room.right()) {
        painter->drawText(QRectF(start, 0, wide + 1, Height), Qt::AlignLeft | Qt::AlignVCenter | Qt::TextSingleLine, name);
    } else {
        painter->drawText(room, Qt::AlignLeft | Qt::AlignVCenter | Qt::TextSingleLine, m.elidedText(name, Qt::ElideRight, room.width()));
    }
    m_left->paint(painter, area);
    m_right->paint(painter, area);
    painter->restore();
}

// Three averages in a row look like the soft blur of a lens.
static void soften(std::vector<float> &d, int w, int h, int r)
{
    std::vector<float> out(d.size());
    const auto line = [&](int from, int step, int n) {
        float sum = 0;
        for (int i = -r; i <= r; ++i) {
            sum += i >= 0 && i < n ? d[from + i * step] : 0;
        }
        for (int i = 0; i < n; ++i) {
            out[from + i * step] = sum / (2 * r + 1);
            sum += (i + r + 1 < n ? d[from + (i + r + 1) * step] : 0) - (i - r >= 0 ? d[from + (i - r) * step] : 0);
        }
    };
    for (int pass = 0; pass < 3; ++pass) {
        for (int y = 0; y < h; ++y) {
            line(y * w, 1, w);
        }
        d.swap(out);
        for (int x = 0; x < w; ++x) {
            line(x, w, h);
        }
        d.swap(out);
    }
}
static std::shared_ptr<DecorationShadow> cast(int reach, int down, qreal strength)
{
    // Around a small window. KWin stretches what lies between its corners.
    const int body = int(Radius) * 2 + 2 * reach + 1;
    const int side = body + 2 * reach;
    QImage shape(side, side, QImage::Format_ARGB32_Premultiplied);
    shape.fill(Qt::transparent);
    {
        QPainter p(&shape);
        p.setRenderHint(QPainter::Antialiasing);
        p.setPen(Qt::NoPen);
        p.setBrush(Qt::black);
        p.drawRoundedRect(QRectF(reach, reach, body, body), Radius, Radius);
    }
    std::vector<float> a(size_t(side) * side);
    for (int y = 0; y < side; ++y) {
        const auto *row = reinterpret_cast<const QRgb *>(shape.constScanLine(y));
        for (int x = 0; x < side; ++x) {
            a[size_t(y) * side + x] = qAlpha(row[x]) / 255.0f;
        }
    }
    soften(a, side, side, reach / 3);
    QImage image(side, side, QImage::Format_ARGB32_Premultiplied);
    for (int y = 0; y < side; ++y) {
        auto *row = reinterpret_cast<QRgb *>(image.scanLine(y));
        for (int x = 0; x < side; ++x) {
            row[x] = qRgba(0, 0, 0, int(std::lround(a[size_t(y) * side + x] * strength * 255)));
        }
    }
    {
        // Nothing below the window itself, which may be seen through.
        QPainter p(&image);
        p.setRenderHint(QPainter::Antialiasing);
        p.setPen(Qt::NoPen);
        p.setBrush(Qt::black);
        p.setCompositionMode(QPainter::CompositionMode_DestinationOut);
        p.drawRoundedRect(QRectF(reach, reach - down, body, body).adjusted(1, 1, -1, -1), Radius, Radius);
    }
    auto s = std::make_shared<DecorationShadow>();
    s->setPadding(QMarginsF(reach, reach - down, reach, reach + down));
    s->setInnerShadowRect(QRectF(side / 2, side / 2, 1, 1));
    s->setShadow(image);
    return s;
}
void Frame::shade()
{
    static std::weak_ptr<DecorationShadow> kept[2];
    const int on = window()->isActive();
    auto s = kept[on].lock();
    if (!s) {
        s = on ? cast(42, 12, 0.55) : cast(30, 7, 0.36);
        kept[on] = s;
    }
    setShadow(s);
}

Button::Button(DecorationButtonType type, Decoration *frame, QObject *parent)
    : DecorationButton(type, frame, parent)
{
    const auto w = frame->window();
    const auto bind = [this](bool can, auto signal, const DecoratedWindow *w) {
        setVisible(can);
        connect(w, signal, this, &Button::setVisible);
    };
    switch (type) {
    case DecorationButtonType::Close:
        bind(w->isCloseable(), &DecoratedWindow::closeableChanged, w);
        break;
    case DecorationButtonType::Maximize:
        bind(w->isMaximizeable(), &DecoratedWindow::maximizeableChanged, w);
        break;
    case DecorationButtonType::Minimize:
        bind(w->isMinimizeable(), &DecoratedWindow::minimizeableChanged, w);
        break;
    case DecorationButtonType::ContextHelp:
        bind(w->providesContextHelp(), &DecoratedWindow::providesContextHelpChanged, w);
        break;
    case DecorationButtonType::Shade:
        bind(w->isShadeable(), &DecoratedWindow::shadeableChanged, w);
        break;
    case DecorationButtonType::ApplicationMenu:
        bind(w->hasApplicationMenu(), &DecoratedWindow::hasApplicationMenuChanged, w);
        break;
    case DecorationButtonType::Menu:
        connect(w, &DecoratedWindow::iconChanged, this, [this] {
            update();
        });
        break;
    default:
        break;
    }
    m_glow.setDuration(130);
    m_glow.setStartValue(0.0);
    m_glow.setEndValue(1.0);
    connect(&m_glow, &QVariantAnimation::valueChanged, this, [this] {
        update();
    });
    connect(this, &DecorationButton::hoveredChanged, this, [this](bool in) {
        m_glow.setDirection(in ? QAbstractAnimation::Forward : QAbstractAnimation::Backward);
        if (m_glow.state() != QAbstractAnimation::Running) {
            m_glow.start();
        }
    });
}

void Button::paint(QPainter *p, const QRectF &area)
{
    if (!isVisible() || !geometry().intersects(area)) {
        return;
    }
    const auto frame = static_cast<Frame *>(decoration());
    const QRectF g = geometry();
    const QPointF c = g.center();
    p->save();
    p->setRenderHint(QPainter::Antialiasing);
    if (type() == DecorationButtonType::Menu) {
        const qreal s = 18;
        frame->window()->icon().paint(p, QRectF(c.x() - s / 2, c.y() - s / 2, s, s).toRect());
        p->restore();
        return;
    }
    const qreal t = m_glow.state() == QAbstractAnimation::Running ? m_glow.currentValue().toReal() : (isHovered() ? 1.0 : 0.0);
    const bool close = type() == DecorationButtonType::Close;
    const QColor ink = frame->text();
    // A quiet circle that wakes up below the pointer.
    p->setPen(Qt::NoPen);
    p->setBrush(faint(ink, 0.075 + 0.11 * (close ? 0 : t) + (isPressed() ? 0.08 : 0)));
    p->drawEllipse(g);
    if (close && t > 0) {
        p->setBrush(faint(isPressed() ? QColor(0xa8, 0x40, 0x2c) : QColor(0xc2, 0x55, 0x3e), t));
        p->drawEllipse(g);
    }
    if (isChecked() && type() != DecorationButtonType::Maximize) {
        p->setBrush(faint(ink, 0.22));
        p->drawEllipse(g);
    }
    QColor line = close && t > 0.5 ? QColor(Qt::white) : ink;
    line.setAlphaF(line.alphaF() * (0.8 + 0.2 * t));
    p->setPen(QPen(line, 1.5, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
    p->setBrush(Qt::NoBrush);
    p->translate(c);
    const auto arrow = [p](qreal y, qreal way) {
        p->drawPolyline(QPolygonF{QPointF(-4, y + 2 * way), QPointF(0, y - 2 * way), QPointF(4, y + 2 * way)});
    };
    switch (type()) {
    case DecorationButtonType::Close:
        p->drawLine(QPointF(-3.6, -3.6), QPointF(3.6, 3.6));
        p->drawLine(QPointF(3.6, -3.6), QPointF(-3.6, 3.6));
        break;
    case DecorationButtonType::Maximize:
        if (isChecked()) {
            p->drawRoundedRect(QRectF(-4.4, -2.2, 6.6, 6.6), 1.8, 1.8);
            p->drawPolyline(QPolygonF{QPointF(-1.6, -4.6), QPointF(4.6, -4.6), QPointF(4.6, 1.6)});
        } else {
            p->drawRoundedRect(QRectF(-4.1, -4.1, 8.2, 8.2), 2.2, 2.2);
        }
        break;
    case DecorationButtonType::Minimize:
        p->drawLine(QPointF(-4.2, 0), QPointF(4.2, 0));
        break;
    case DecorationButtonType::KeepAbove:
        arrow(-2.4, 1);
        arrow(2.4, 1);
        break;
    case DecorationButtonType::KeepBelow:
        arrow(-2.4, -1);
        arrow(2.4, -1);
        break;
    case DecorationButtonType::Shade:
        p->drawLine(QPointF(-4.2, -3.6), QPointF(4.2, -3.6));
        arrow(1.6, isChecked() ? -1 : 1);
        break;
    case DecorationButtonType::OnAllDesktops:
        p->setBrush(line);
        p->drawEllipse(QPointF(0, 0), isChecked() ? 3.4 : 2.0, isChecked() ? 3.4 : 2.0);
        break;
    case DecorationButtonType::ApplicationMenu:
        for (qreal y : {-3.6, 0.0, 3.6}) {
            p->drawLine(QPointF(-4.2, y), QPointF(4.2, y));
        }
        break;
    case DecorationButtonType::ContextHelp: {
        QFont f = p->font();
        f.setPixelSize(13);
        f.setBold(true);
        p->setFont(f);
        p->drawText(QRectF(-8, -8, 16, 16), Qt::AlignCenter, QStringLiteral("?"));
        break;
    }
    default:
        p->drawEllipse(QPointF(0, 0), 3, 3);
        break;
    }
    p->restore();
}
}

#include "frame.moc"
