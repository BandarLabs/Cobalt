#include "tab.h"
#include <QApplication>
#include <QCryptographicHash>
#include <QFileInfo>
#include <QImageIOPlugin>
#include <QJsonDocument>
#include <QJsonObject>
#include <QPointer>
#include <QProcess>
#include <QSaveFile>
#include <QTemporaryFile>
#include <QTimer>
#include <dlfcn.h>
#include <sys/stat.h>
#include <unistd.h>

namespace {
constexpr auto base = "/mnt/onboard/.adds/cobalt-tab/";
constexpr auto library = "/usr/local/Kobo/imageformats/libcobalttab.so";
constexpr int qt = QT_VERSION >> 16;

QByteArray read(const QString &name, int limit) {
    QFile f(name);
    if (!f.open(QIODevice::ReadOnly)) return {};
    auto bytes = f.read(limit + 1);
    return bytes.size() <= limit ? bytes : QByteArray();
}

QByteArray mode() {
    if (!cobalt::matches(read("/mnt/onboard/.kobo/version",512), qt)) return {};
    const auto value = read(QString(base)+"mode",32).trimmed();
#ifdef TRIAL_SHA
    if (value=="trial") return value;
#else
    if (value=="probe") return value;
#endif
#if QT_VERSION < QT_VERSION_CHECK(6,0,0)
    if (value=="launch" || value=="launch-alongside" || value=="probe-alongside") return value;
#endif
    return {};
}

// Run exactly the bundled read-only doctor. Copy verified bytes into private
// tmpfs so USB removal cannot change the program that gets executed.
void probe(QPushButton *button) {
    const auto bytes = read(QString(base)+"kobo-doctor", 2*1024*1024);
    if (bytes.isEmpty() || QCryptographicHash::hash(bytes,QCryptographicHash::Sha256).toHex()!=PROBE_SHA) {
        button->setText("Invalid");
        return;
    }
    auto *proc = new QProcess(qApp);
    auto *file = new QTemporaryFile("/tmp/cobalt-probe-XXXXXX", proc);
    if (!file->open() || file->write(bytes)!=bytes.size() || !file->flush() ||
        !file->setPermissions(QFile::ReadOwner | QFile::ExeOwner)) {
        proc->deleteLater();
        button->setText("Error");
        return;
    }
    const auto path = file->fileName();
    // QTemporaryFile::close can keep the writable descriptor open (ETXTBSY).
    file->setAutoRemove(false);
    delete file;
    QPointer<QPushButton> tab(button);
    QObject::connect(proc, &QObject::destroyed, [path] { QFile::remove(path); });
    auto *timer = new QTimer(proc);
    timer->setSingleShot(true);
    QObject::connect(timer,&QTimer::timeout,proc,&QProcess::kill);
    QObject::connect(proc,static_cast<void(QProcess::*)(int,QProcess::ExitStatus)>(&QProcess::finished),
                     proc,[proc,tab](int code, QProcess::ExitStatus status) {
        auto result = proc->readAllStandardOutput();
#if QT_VERSION >= QT_VERSION_CHECK(6,0,0) && !defined(TRIAL_SHA)
        // Keep service addresses and process details off the USB volume.
        // A missing prerequisite is useful evidence, so still save the report.
        const auto parsed = QJsonDocument::fromJson(result);
        if (parsed.isObject()) {
            auto obj = parsed.object();
            const auto version = read("/mnt/onboard/.kobo/version",512).split(',').value(2);
            const char *fifo = version.startsWith("6.") ? "/run/kobo/udev/fifo"
                                                        : "/tmp/nickel-hardware-status";
            struct stat st{};
            QJsonObject checks;
            checks.insert("event_fifo", !lstat(fifo,&st) && S_ISFIFO(st.st_mode));
            checks.insert("session_bus", !qgetenv("DBUS_SESSION_BUS_ADDRESS").isEmpty());
            checks.insert("dbus_send", QFileInfo("/usr/bin/dbus-send").isExecutable());
            checks.insert("sickel", QFileInfo("/usr/local/Kobo/sickel").isExecutable());
            checks.insert("bootcount", QFileInfo("/usr/bin/bootcount-ctl").isExecutable());
            checks.insert("reboot", QFileInfo("/sbin/reboot").isExecutable());
            checks.insert("supplicant", QFileInfo("/usr/sbin/wpa_supplicant").isExecutable());
            obj.insert("tab_checks", checks);
            result = QJsonDocument(obj).toJson(QJsonDocument::Compact);
        }
#endif
        QSaveFile report(QString(base)+"report.json");
        bool saved = status==QProcess::NormalExit && code==0 && result.size()<256*1024 &&
                     QJsonDocument::fromJson(result).isObject() && mode().startsWith("probe") &&
                     report.open(QIODevice::WriteOnly) && report.write(result)==result.size() && report.commit();
        if (tab) tab->setText(saved ? "Saved" : "Error");
        proc->deleteLater();
    });
#if QT_VERSION < QT_VERSION_CHECK(5,6,0)
    auto failed = static_cast<void(QProcess::*)(QProcess::ProcessError)>(&QProcess::error);
#else
    auto failed = &QProcess::errorOccurred;
#endif
    QObject::connect(proc,failed,proc,[proc,tab](QProcess::ProcessError err) {
        if (err!=QProcess::FailedToStart) return;
        if (tab) tab->setText("Error");
        proc->deleteLater();
    });
    QProcessEnvironment env;
    env.insert("KOBO_DOCTOR_JSON","1");
    proc->setProcessEnvironment(env);
    proc->start(path,QStringList());
    timer->start(15000);
}

#ifdef TRIAL_SHA
bool verified(const QString &path, const QByteArray &expected) {
    QFileInfo info(path);
    if (!info.isFile() || info.isSymLink() || !info.isExecutable() ||
        info.size() <= 0 || info.size() > 32*1024*1024) return false;
    QFile file(path);
    QCryptographicHash hash(QCryptographicHash::Sha256);
    return file.open(QIODevice::ReadOnly) && hash.addData(&file) &&
           hash.result().toHex()==expected;
}

void launchTrial(QPushButton *tab) {
    const QString root = "/mnt/onboard/.adds/cobalt/bin/";
    if (!verified(root+"kobod", TRIAL_SHA) ||
        !verified(root+"kobo-launcher", LAUNCHER_SHA) ||
        !verified(root+"kobo-books", BOOKS_SHA) ||
        QFileInfo::exists(QString(base)+"attempted") ||
        !QFileInfo(QString(base)+"report.json").isFile() || mode()!="trial") {
        tab->setText("Invalid");
        return;
    }
    // Start with clean streams and environment. The runtime discovers
    // the session bus from the running reader.
    QProcess process;
    process.setProgram(root+"kobod");
    process.setArguments({"--qt6-pilot"});
    QProcessEnvironment env;
    env.insert("PATH","/usr/sbin:/usr/bin:/sbin:/bin");
    env.insert("KOBO_PRESENT_UNLOCK","OWNER_ATTENDED_PANEL_SESSION");
    env.insert("KOBO_SESSION_SECONDS","300");
    env.insert("KOBO_IDLE_SECONDS","120");
    process.setProcessEnvironment(env);
    process.setWorkingDirectory("/");
    process.setStandardInputFile(QProcess::nullDevice());
    process.setStandardOutputFile(QString(base)+"session.log");
    process.setProcessChannelMode(QProcess::MergedChannels);
    tab->setText(process.startDetached() ? "Starting" : "Error");
}
#endif

void begin() {
    if (!qobject_cast<QApplication *>(QCoreApplication::instance()) ||
        QFileInfo("/proc/self/exe").canonicalFilePath()!="/usr/local/Kobo/nickel") return;
    Dl_info info{};
    struct stat st{};
    if (!dladdr(reinterpret_cast<void *>(&begin),&info) || !info.dli_fname ||
        QFileInfo(info.dli_fname).absoluteFilePath()!=library || lstat(library,&st) ||
        !S_ISREG(st.st_mode) || !dlopen(library,RTLD_LAZY | RTLD_NODELETE)) return;
    // One session only. Never register UI callbacks if removal fails.
    if (unlink(library)!=0) return;
    auto *timer = new QTimer(qApp);
    QObject::connect(timer,&QTimer::timeout,timer,[timer, attempts=0]() mutable {
        if (++attempts>45) { timer->deleteLater(); return; }
        const auto selected = mode();
        if (selected.isEmpty()) return;
        for (auto *widget : QApplication::allWidgets()) {
            if (!widget->inherits("MainNavView")) continue;
            auto *tab = cobalt::attach(widget,qt==6 || selected.endsWith("-alongside"));
            if (!tab) continue;
            QObject::connect(tab,&QPushButton::clicked,tab,[selected,tab] {
                tab->setEnabled(false);
                if (selected!=mode()) { tab->setText("Disabled"); return; }
#if QT_VERSION < QT_VERSION_CHECK(6,0,0)
                if (selected.startsWith("launch")) {
                    QString script = "/mnt/onboard/.adds/cobalt-launch.sh";
                    bool ok = QFileInfo(script).isFile() && QProcess::startDetached("/bin/sh",QStringList()<<script);
                    tab->setText(ok ? "Starting" : "Error");
                    return;
                }
#endif
#ifdef TRIAL_SHA
                launchTrial(tab);
                return;
#endif
                tab->setText("Checking");
                probe(tab);
            });
            timer->deleteLater();
            return;
        }
    });
    timer->start(1000);
}
}
Q_COREAPP_STARTUP_FUNCTION(begin)

class CobaltTabPlugin final : public QImageIOPlugin {
    Q_OBJECT
    Q_PLUGIN_METADATA(IID "org.qt-project.Qt.QImageIOHandlerFactoryInterface" FILE "plugin.json")
public:
    Capabilities capabilities(QIODevice *, const QByteArray &) const override { return {}; }
    QImageIOHandler *create(QIODevice *, const QByteArray &) const override { return nullptr; }
};
#include "plugin.moc"
