#include "tab.h"
#include <QHBoxLayout>
#include <QLabel>
#include <QPainter>
#include <QTouchEvent>

namespace cobalt {
bool matches(const QByteArray &version, int qt) {
    const auto fields = version.trimmed().split(',');
    if (fields.size() != 6 || fields.first().size() < 5) return false;
    const auto product = fields.last();
#define TARGET(model,code,fw,major) \
    if (qt == major && fields.first().startsWith(#model) && fields.at(2) == #fw \
        && product == "00000000-0000-0000-0000-000000000" #code) return true;
#include "targets.inc"
#undef TARGET
    return false;
}

namespace {
// A plain Qt control, never a manually allocated private MainNavButton.
class Tab final : public QPushButton {
    bool tracking = false;
public:
    explicit Tab(QWidget *nav) : QPushButton("Cobalt", nav) {
        setObjectName("cobaltPilotButton");
        setFocusPolicy(Qt::NoFocus);
        setAttribute(Qt::WA_AcceptTouchEvents);
        setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Expanding);
    }
    QSize minimumSizeHint() const override { return QSize(0,0); }
    QSize sizeHint() const override { return QSize(0,0); }

    bool event(QEvent *e) override {
        if (e->type() == QEvent::TouchCancel || e->type() == QEvent::Hide) {
            tracking = false;
            setDown(false);
        }
        if (e->type() != QEvent::TouchBegin && e->type() != QEvent::TouchUpdate &&
            e->type() != QEvent::TouchEnd) return QPushButton::event(e);
        auto *touch = static_cast<QTouchEvent *>(e);
#if QT_VERSION >= QT_VERSION_CHECK(6,0,0)
        const auto points = touch->points();
        const bool inside = points.size() == 1 && rect().contains(points.first().position().toPoint());
#else
        const auto points = touch->touchPoints();
        const bool inside = points.size() == 1 && rect().contains(points.first().pos().toPoint());
#endif
        tracking = inside && isEnabled() && (tracking || e->type() == QEvent::TouchBegin);
        const bool activate = tracking && e->type() == QEvent::TouchEnd;
        if (e->type() == QEvent::TouchEnd) tracking = false;
        setDown(tracking);
        e->accept();
        if (activate) click();
        return true;
    }
    void paintEvent(QPaintEvent *) override {
        QPainter p(this);
        const auto ink = palette().color(QPalette::WindowText);
        const auto paper = palette().color(QPalette::Window);
        p.fillRect(rect(), isDown() ? ink : paper);
        p.setPen(isDown() ? paper : ink);
        const int s = height()*35/100;
        const QRect tile((width()-s)/2, height()/7, s, s);
        auto pen = p.pen();
        pen.setWidth(qMax(1, height()/52));
        p.setPen(pen);
        p.drawRect(tile);
        auto f = font();
        f.setPixelSize(qMax(1,s*55/100));
        f.setBold(true);
        p.setFont(f);
        p.drawText(tile,Qt::AlignCenter,"Co");
        f.setBold(false);
        f.setPixelSize(qMax(1,qMin(height()*28/100,width()/4)));
        p.setFont(f);
        p.drawText(QRect(0,height()/2,width(),height()*45/100),Qt::AlignCenter,text());
    }
};
}

QPushButton *attach(QWidget *nav, bool alongside) {
    if (!nav || !nav->inherits("MainNavView") || !nav->isVisible() ||
        nav->layoutDirection()!=Qt::LeftToRight || nav->findChild<QWidget *>("cobaltPilotButton")) return nullptr;
    auto *more = nav->findChild<QWidget *>("moreButton");
    if (!more || !more->isVisible()) return nullptr;
    // Only the live, horizontal row containing More. A layout change disables the pilot.
    for (auto *row : nav->findChildren<QHBoxLayout *>()) {
        if (row->direction()!=QBoxLayout::LeftToRight || row->indexOf(more)<0) continue;
#if QT_VERSION >= QT_VERSION_CHECK(6,0,0)
        // Validate the full row, including hidden controls.
        const int anchor = row->indexOf(more);
        const QStringList slotsInOrder = {"homeButton", "booksButton", "activityButton",
                                          "notebooksButton", "discoverButton", "moreButton", "nmButton"};
        int last = -1;
        bool books = false;
        if (row->count()>slotsInOrder.size()) return nullptr;
        for (int i=0; i<row->count(); ++i) {
            auto *w = row->itemAt(i)->widget();
            if (!w || !w->inherits("MainNavButton")) return nullptr;
            const int slot = slotsInOrder.indexOf(w->objectName());
            if (slot<=last || (w->objectName()=="nmButton" && !alongside)) return nullptr;
            last = slot;
            if (w->objectName()=="booksButton") books = w->isVisible();
        }
        if (!books) return nullptr;
#else
        // Clara firmware can keep a hidden Notebooks or Activity control.
        // Check visible positions and reject unknown extra controls.
        int visible = 0;
        const int anchor = row->indexOf(more);
        if (row->count()>7) return nullptr;
        for (int i=0; i<row->count(); ++i) {
            auto *w = row->itemAt(i)->widget();
            if (!w || !w->inherits("MainNavButton")) return nullptr;
            if (w->isHidden() && (w->objectName()=="notebooksButton" ||
                                  w->objectName()=="activityButton")) continue;
            if (w->isHidden() || (w==more)!=(visible==3)) return nullptr;
            if (visible>=4 && (!alongside || visible!=4 || w->objectName()!="nmButton")) return nullptr;
            ++visible;
        }
        if (visible<4) return nullptr;
#endif
        auto *button = new Tab(nav);
        if (auto *label=more->findChild<QLabel *>()) button->setFont(label->font());
        button->setPalette(more->palette());
        row->addWidget(button, qMax(1,row->stretch(anchor)));
        button->show();
        return button;
    }
    return nullptr;
}
}
