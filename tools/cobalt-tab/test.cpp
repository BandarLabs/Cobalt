#include "tab.h"
#include <QHBoxLayout>
#include <QtTest>

class MainNavButton : public QWidget { Q_OBJECT };
class MainNavView : public QWidget {
    Q_OBJECT
public:
    QHBoxLayout *row = new QHBoxLayout(this);
    MainNavView() {
        for (auto name : {"homeButton","booksButton","discoverButton","moreButton"}) add(name);
        resize(960,120);
        show();
    }
    void add(const char *name) {
        auto *b = new MainNavButton;
        b->setObjectName(name);
        row->addWidget(b,1);
        b->show();
    }
};

class Navigation : public QObject {
    Q_OBJECT
private slots:
    void devices() {
        const auto bw = QByteArray("N3651000,4.9.77,4.46.23852,x,y,00000000-0000-0000-0000-000000000391\n");
        QVERIFY(cobalt::matches(bw,5));
        QVERIFY(!cobalt::matches(bw,6));
        QVERIFY(!cobalt::matches(bw.left(50),5));
        QVERIFY(!cobalt::matches(QByteArray(bw).replace("391","393"),5));
        QVERIFY(!cobalt::matches(QByteArray(bw).replace("23852","99999"),5));
        QSet<QByteArray> builds;
#define TARGET(model,code,fw,major) if (major==6) builds.insert(#fw);
#include "targets.inc"
#undef TARGET
        QCOMPARE(builds.size(),3);
        for (const auto &fw : builds) {
            auto colour = QByteArray(bw).replace("N365","N367").replace("391","393").replace("4.46.23852",fw);
            QVERIFY(cobalt::matches(colour,6));
            QVERIFY(!cobalt::matches(colour,5));
            auto libra = QByteArray(colour).replace("N367","N428").replace("393","390");
            QVERIFY(cobalt::matches(libra,6));
            QVERIFY(!cobalt::matches(libra,5));
            QVERIFY(!cobalt::matches(QByteArray(libra).replace("390","393"),6));
        }
    }
    void dedicated() {
        MainNavView nav;
        int taps=0;
        auto *tab = cobalt::attach(&nav,false);
        QVERIFY(tab);
        connect(tab,&QPushButton::clicked,tab,[&] { ++taps; tab->setEnabled(false); });
        QVERIFY(!cobalt::attach(&nav,false));
        nav.row->activate();
        QCOMPARE(nav.row->count(),5);
        QCOMPARE(nav.row->indexOf(tab),4);
        QVERIFY(tab->geometry().left()>nav.row->itemAt(3)->geometry().right());
        QVERIFY(tab->width()>120 && tab->height()>80);
        QTest::mouseClick(tab,Qt::LeftButton);
        QTest::mouseClick(tab,Qt::LeftButton);
        QCOMPARE(taps,1);
    }
    void touch() {
        MainNavView nav;
        int taps=0;
        auto *tab = cobalt::attach(&nav,false);
        QVERIFY(tab);
        connect(tab,&QPushButton::clicked,tab,[&] { ++taps; });
        nav.row->activate();
        QVERIFY(QTest::qWaitForWindowExposed(&nav));
        QVERIFY(tab->isVisible());
        QVERIFY(nav.childAt(tab->geometry().center())==tab);
        auto *finger = QTest::createTouchDevice();
        QPoint p = tab->rect().center();
        QTest::touchEvent(&nav,finger).press(0,p,tab);
        QTest::touchEvent(&nav,finger).release(0,p,tab);
        QCOMPARE(taps,1);
        QTest::touchEvent(&nav,finger).press(0,p,tab);
        QTest::touchEvent(&nav,finger).move(0,QPoint(-30,0),tab);
        QTest::touchEvent(&nav,finger).release(0,p,tab);
        QCOMPARE(taps,1);
    }
    void existingMenu() {
        MainNavView nav;
        nav.add("nmButton");
        QVERIFY(!cobalt::attach(&nav,false));
        auto *tab = cobalt::attach(&nav,true);
        QVERIFY(tab);
        QCOMPARE(nav.row->indexOf(tab),5);
        QCOMPARE(nav.row->itemAt(4)->widget()->objectName(),QString("nmButton"));
    }
    void hiddenNotebooks() {
        MainNavView nav;
        auto *notebooks = new MainNavButton;
        notebooks->setObjectName("notebooksButton");
        nav.row->insertWidget(2,notebooks);
        notebooks->hide();
        auto *tab = cobalt::attach(&nav,false);
        QVERIFY(tab);
        QCOMPARE(nav.row->indexOf(tab),5);
    }
    void qt6Layouts() {
        for (bool sideloaded : {false,true}) {
            for (bool notebooks : {false,true}) {
                MainNavView nav;
                int i=2;
                for (auto name : {"activityButton","notebooksButton"}) {
                    auto *extra = new MainNavButton;
                    extra->setObjectName(name);
                    nav.row->insertWidget(i++,extra);
                    extra->setVisible(extra->objectName()=="activityButton" ? sideloaded : notebooks);
                }
                nav.row->itemAt(0)->widget()->setVisible(!sideloaded);
                nav.row->itemAt(4)->widget()->setVisible(!sideloaded);
                nav.resize(notebooks ? 1264 : 1072,120);
                auto *tab = cobalt::attach(&nav,true);
                QVERIFY(tab);
                nav.row->activate();
                QCOMPARE(nav.row->indexOf(tab),6);
                QVERIFY(tab->width()>125);
                QVERIFY(tab->x()>nav.row->itemAt(5)->widget()->geometry().right());
            }
        }
    }
    void changedRow() {
        MainNavView nav;
        nav.row->itemAt(1)->widget()->hide();
        QVERIFY(!cobalt::attach(&nav,true));
        nav.row->itemAt(1)->widget()->show();
        nav.row->itemAt(2)->widget()->setObjectName("unknown");
        QVERIFY(!cobalt::attach(&nav,true));
        nav.row->itemAt(2)->widget()->setObjectName("booksButton");
        QVERIFY(!cobalt::attach(&nav,true));
    }
    void unknownLayouts() {
        MainNavView nav;
        nav.hide();
        QVERIFY(!cobalt::attach(&nav,false));
        nav.show();
        nav.setLayoutDirection(Qt::RightToLeft);
        QVERIFY(!cobalt::attach(&nav,false));
        nav.setLayoutDirection(Qt::LeftToRight);
        nav.add("unknown");
        QVERIFY(!cobalt::attach(&nav,true));
        delete nav.row->takeAt(4);
        nav.row->itemAt(3)->widget()->hide();
        QVERIFY(!cobalt::attach(&nav,false));
    }
};
QTEST_MAIN(Navigation)
#include "test.moc"
