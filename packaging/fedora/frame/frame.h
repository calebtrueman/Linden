// The frame around windows, drawn by KWin, in the shapes of Smooth.
#pragma once
#include <KDecoration3/DecoratedWindow>
#include <KDecoration3/Decoration>
#include <KDecoration3/DecorationButton>
#include <KDecoration3/DecorationButtonGroup>
#include <QVariantAnimation>
#include <memory>

namespace Smooth
{
class Frame : public KDecoration3::Decoration
{
    Q_OBJECT
public:
    explicit Frame(QObject *parent = nullptr, const QVariantList &args = {});
    void paint(QPainter *painter, const QRectF &area) override;
    QColor back() const;
    QColor text() const;

public Q_SLOTS:
    bool init() override;

private:
    void measure();
    void arrange();
    void shade();
    bool whole() const;
    std::unique_ptr<KDecoration3::DecorationButtonGroup> m_left;
    std::unique_ptr<KDecoration3::DecorationButtonGroup> m_right;
};

class Button : public KDecoration3::DecorationButton
{
    Q_OBJECT
public:
    explicit Button(KDecoration3::DecorationButtonType type, KDecoration3::Decoration *frame, QObject *parent = nullptr);
    void paint(QPainter *painter, const QRectF &area) override;

private:
    QVariantAnimation m_glow;
};
}
