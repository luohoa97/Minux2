// A window with a button and a line to write in. The window's color shows how far the
// test is: every step has to work before the next color comes.

#include <QtWidgets>

int main(int argc, char **argv) {
    QApplication app(argc, argv);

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
        if (line->text() == "Hi Minux") {
            show_color("#40c060");
        }
    });

    window.resize(400, 250);
    window.show();
    return app.exec();
}
