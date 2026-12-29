// A window with a button and a line to write in. The window's color shows how far the
// test is: every step has to work before the next color comes.

#include <QtWidgets>

// Whether another program gets this text and gives it back.
static bool comes_back(const QString &text) {
    QProcess process;
    process.start("nosuch", {});
    if (process.waitForStarted() || process.error() != QProcess::FailedToStart) {
        return false;
    }
    process.start("cat", {});
    process.write(text.toUtf8());
    process.closeWriteChannel();
    return process.waitForFinished() && process.exitStatus() == QProcess::NormalExit &&
           process.exitCode() == 0 && process.readAll() == text.toUtf8();
}

// Constructors run before `main`, but on its thread. Otherwise Qt sends the signals of
// such an object to a thread that never looks for them.
static QObject early;

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    if (early.thread() != app.thread()) {
        return 1;
    }

    QWidget window;
    window.setWindowTitle("Qt on Minux");
    auto show_color = [&](const char *color) {
        window.setStyleSheet(QString("QWidget#window { background: %1 }").arg(color));
    };
    window.setObjectName("window");
    show_color("#e0c040");

    auto *button = new QPushButton("Click me");
    auto *line = new QLineEdit;
    auto *rows = new QVBoxLayout(&window);
    rows->addWidget(button);
    rows->addWidget(line);
    rows->addStretch();

    QObject::connect(button, &QPushButton::clicked, [&] {
        show_color("#4080e0");
        line->setFocus();
    });
    QObject::connect(line, &QLineEdit::returnPressed, [&] {
        if (line->text() != "Hi Minux" || !comes_back(line->text())) {
            return;
        }
        // The same without waiting, so the window goes on meanwhile.
        auto *process = new QProcess(&window);
        QObject::connect(process, &QProcess::finished, [&, process](int code) {
            if (code == 1 && process->exitStatus() == QProcess::NormalExit) {
                show_color("#40c060");
            }
        });
        process->start("false", {});
    });

    window.resize(400, 250);
    window.show();
    return app.exec();
}
