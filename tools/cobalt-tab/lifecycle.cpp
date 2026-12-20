#include <QHBoxLayout>
#include <QJsonDocument>
#include <QJsonObject>
#include <QPluginLoader>
#include <QPushButton>
#include <QtTest>

class MainNavButton : public QWidget { Q_OBJECT };
class MainNavView : public QWidget { Q_OBJECT };

class Lifecycle : public QObject {
    Q_OBJECT
    static bool write(const QString &path,const QByteArray &data) {
        QFile f(path);
        return f.open(QIODevice::WriteOnly) && f.write(data)==data.size();
    }
private slots:
    void oneSession() {
        const QString onboard = ROOT "/mnt/onboard/";
        const QString pilot = onboard+".adds/cobalt-tab/";
        const QString image = ROOT "/usr/local/Kobo/imageformats/";
        const QString plugin = image+"libcobalttab.so";
        QVERIFY(QDir().mkpath(pilot));
        QVERIFY(QDir().mkpath(onboard+".kobo"));
        QVERIFY(QDir().mkpath(image));
        QFile::remove(plugin);
        QFile::remove(pilot+"report.json");
        QFile::remove(pilot+"kobo-doctor");
        QByteArray version;
#define TARGET(model,code,fw,major) if (major==6) version = #model "12345,x," #fw ",x,y,00000000-0000-0000-0000-000000000" #code;
#include "targets.inc"
#undef TARGET
        QVERIFY(!version.isEmpty());
        QVERIFY(write(onboard+".kobo/version",version));
        const auto scenario = qgetenv("PILOT_TEST");
        bool trial = scenario.startsWith("trial");
        if (trial) {
            const QString bin = onboard+".adds/cobalt/bin/";
            QVERIFY(QDir().mkpath(bin));
            for (const auto name : {"kobod","kobo-launcher","kobo-books"}) {
                QFile::remove(bin+name);
                QVERIFY(QFile::copy(TRIAL_FIXTURE,bin+name));
            }
            QFile::remove(pilot+"session.log");
            QFile::remove(pilot+"attempted");
            QVERIFY(write(pilot+"report.json","{}"));
            QVERIFY(write(pilot+"mode","trial\n"));
            if (scenario=="trial-already") QVERIFY(write(pilot+"attempted","x"));
            if (scenario=="trial-corrupt") QVERIFY(write(bin+"kobo-launcher","wrong"));
            if (scenario=="trial-missing") QVERIFY(QFile::remove(pilot+"report.json"));
        } else {
            QVERIFY(write(pilot+"mode","probe\n"));
        }
        QVERIFY(QFile::copy(FIXTURE,pilot+"kobo-doctor"));
        QVERIFY(QFile::copy(trial ? TRIAL_PLUGIN : PLUGIN,plugin));
        MainNavView nav;
        auto *row = new QHBoxLayout(&nav);
        for (auto name : {"homeButton","booksButton","discoverButton","moreButton"}) {
            auto *button = new MainNavButton;
            button->setObjectName(name);
            row->addWidget(button,1);
        }
        nav.resize(900,120);
        nav.show();
        QPluginLoader loader(plugin);
        QVERIFY2(loader.load(),qPrintable(loader.errorString()));
        QVERIFY(!QFile::exists(plugin));
        QTRY_COMPARE(row->count(),5);
        auto *tab = nav.findChild<QPushButton *>("cobaltPilotButton");
        QVERIFY(tab);
        if (trial) {
            QVERIFY(!QFile::exists(pilot+"session.log"));
            tab->click();
            QVERIFY(!tab->isEnabled());
            if (scenario=="trial") {
                QCOMPARE(tab->text(),QString("Starting"));
                QFile log(pilot+"session.log");
                QTRY_VERIFY(log.size()>0);
                QVERIFY(log.open(QIODevice::ReadOnly));
                QCOMPARE(log.readAll(),QByteArray("fixture launched\n"));
            } else {
                QCOMPARE(tab->text(),QString("Invalid"));
                QVERIFY(!QFile::exists(pilot+"session.log"));
            }
            return;
        }
        QVERIFY(!QFile::exists(pilot+"report.json"));
        if (scenario=="tamper") QVERIFY(write(pilot+"kobo-doctor","corrupt"));
        if (scenario=="mode") QVERIFY(write(pilot+"mode","launch"));
        tab->click();
        if (!scenario.isEmpty()) {
            QCOMPARE(tab->text(),scenario=="mode" ? QString("Disabled") : QString("Invalid"));
            QVERIFY(!QFile::exists(pilot+"report.json"));
            return;
        }
        QVERIFY(!tab->isEnabled());
        QTRY_COMPARE(tab->text(),QString("Saved"));
        QFile report(pilot+"report.json");
        QVERIFY(report.open(QIODevice::ReadOnly));
        const auto data = QJsonDocument::fromJson(report.readAll()).object();
        QVERIFY(data.value("fixture").toBool());
        const auto checks = data.value("tab_checks").toObject();
        QVERIFY(checks.contains("event_fifo"));
        QVERIFY(checks.value("session_bus").isBool());
        QVERIFY(!checks.value("event_fifo").toBool());
    }
};
QTEST_MAIN(Lifecycle)
#include "lifecycle.moc"
