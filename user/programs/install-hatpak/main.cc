// The window behind a double click on a `.hatpak`. It shows which program that is and who
// signed it, and installs it after a click.
//
// It only draws. The command `hatpak` reads the file, checks it and installs it, as it does in a
// terminal. Installing gives a program no permissions: it has to ask for those later, when it
// first uses one.

#include <QtWidgets>

#include <functional>

class Window : public QWidget {
public:
    explicit Window(const QString &file) : file(file) {
        setWindowTitle("Install a program");
        setWindowIcon(QIcon::fromTheme("package-x-generic"));

        picture->setFixedSize(SIZE, SIZE);
        picture->setPixmap(QIcon::fromTheme("package-x-generic").pixmap(SIZE, SIZE));
        QFont large = title->font();
        large.setPointSizeF(large.pointSizeF() * 1.5);
        large.setBold(true);
        title->setFont(large);
        // All of these can have text from the file.
        for (QLabel *label : {title, summary, origin, message}) {
            label->setTextFormat(Qt::PlainText);
            label->setWordWrap(true);
        }
        progress->setRange(0, 0);
        progress->setTextVisible(false);

        auto *texts = new QVBoxLayout;
        texts->addWidget(title);
        texts->addWidget(summary);
        texts->addSpacing(8);
        texts->addWidget(origin);
        texts->addWidget(message);
        texts->addWidget(progress);
        texts->addStretch();
        auto *top = new QHBoxLayout;
        top->setSpacing(16);
        top->addWidget(picture, 0, Qt::AlignTop);
        top->addLayout(texts, 1);
        auto *buttons = new QHBoxLayout;
        buttons->addStretch();
        buttons->addWidget(close_button);
        buttons->addWidget(main_button);
        auto *all = new QVBoxLayout(this);
        all->setContentsMargins(16, 16, 16, 16);
        all->addLayout(top, 1);
        all->addLayout(buttons);
        resize(460, 230);

        connect(close_button, &QPushButton::clicked, this, &QWidget::close);
        connect(main_button, &QPushButton::clicked, this, [this] { next(); });
        main_button->setDefault(true);

        show_only(QFileInfo(file).fileName(), "Looking at the file...", true);
        run({"show", file}, [this](const QByteArray &output) { found(output); });
    }

protected:
    void keyPressEvent(QKeyEvent *event) override {
        if (event->isAutoRepeat()) {
            // The same key would go from one step to the next.
            return;
        }
        if (event->key() == Qt::Key_Escape) {
            close();
        } else if (event->key() == Qt::Key_Return || event->key() == Qt::Key_Enter) {
            main_button->isVisible() ? main_button->click() : close_button->click();
        }
    }

    // Half an installation helps nobody, and it doesn't take long.
    void closeEvent(QCloseEvent *event) override {
        event->setAccepted(!is_installing);
    }

private:
    static constexpr int SIZE = 64;

    // Runs `hatpak`, and calls this with what it printed. If it fails, the window says why, and
    // there is nothing left to do, unless the window can do without.
    void run(const QStringList &words, std::function<void(const QByteArray &)> then,
             bool is_optional = false) {
        auto *process = new QProcess(this);
        const auto end = [this, process, then, is_optional](bool worked, QString problem) {
            process->deleteLater();
            if (worked) {
                then(process->readAllStandardOutput());
                return;
            }
            if (is_optional) {
                return;
            }
            is_installing = false;
            problem = problem.trimmed();
            if (problem.startsWith("hatpak: ")) {
                problem.remove(0, 8);
            }
            // People don't know the path that the file has for this program.
            problem.replace(file, QFileInfo(file).fileName());
            show_only("This can't be installed", problem, false);
        };
        connect(process, &QProcess::finished, this,
                [end, process](int code, QProcess::ExitStatus status) {
                    const bool worked = status == QProcess::NormalExit && code == 0;
                    end(worked, QString::fromUtf8(process->readAllStandardError()));
                });
        connect(process, &QProcess::errorOccurred, this, [end, process](QProcess::ProcessError e) {
            // Everything else also counts as an end.
            if (e == QProcess::FailedToStart) {
                end(false, process->errorString());
            }
        });
        process->start("/usr/bin/hatpak", words);
        process->closeWriteChannel();
    }

    void show_only(const QString &name, const QString &text, bool is_busy) {
        title->setText(name);
        message->setText(text);
        summary->hide();
        origin->hide();
        progress->setVisible(is_busy);
        main_button->hide();
        close_button->setText(is_busy ? "Cancel" : "Close");
        close_button->show();
        close_button->setFocus();
    }

    // Reads what `hatpak show` says: a word, a tab and a value in each line.
    void found(const QByteArray &output) {
        for (const QString &line : QString::fromUtf8(output).split('\n')) {
            const qsizetype tab = line.indexOf('\t');
            if (tab > 0) {
                about[line.left(tab)] = line.mid(tab + 1);
            }
        }
        title->setText(about["title"] + " " + about["version"]);
        summary->setText(about["summary"]);
        summary->setVisible(about.contains("summary"));
        QString from = "It doesn't say where it's from, so it won't get updates.";
        if (about.contains("repository")) {
            from = "From " + about["repository"] + ", one of your repositories.";
        } else if (about.contains("claims")) {
            from = "It says that it's from " + about["claims"] + ". Nobody checked that.";
        }
        origin->setText(from + "\nSigned with the key " + about["key"]);
        origin->show();
        progress->hide();
        run({"show", "--icon", file}, [this](const QByteArray &output) { found_icon(output); },
            true);
        if (about["state"] == "installed") {
            installed("This version is installed already.");
            return;
        }
        const bool is_update = about["state"].startsWith("update");
        message->setText(is_update ? "This is an " + about["state"] + "." : QString());
        message->setVisible(is_update);
        main_button->setText(is_update ? "Update" : "Install");
        main_button->show();
        main_button->setFocus();
    }

    void found_icon(const QByteArray &png) {
        QPixmap icon;
        if (icon.loadFromData(png, "PNG")) {
            picture->setAlignment(Qt::AlignCenter);
            picture->setPixmap(
                icon.scaled(SIZE, SIZE, Qt::KeepAspectRatio, Qt::SmoothTransformation));
        }
    }

    void next() {
        if (is_installed) {
            // Without arguments, the launcher starts it, which gives it nothing of this program.
            if (QProcess::startDetached(about["name"], {})) {
                close();
            } else {
                message->setText(about["title"] + " can't start.");
            }
            return;
        }
        main_button->hide();
        close_button->hide();
        message->setText("Installing...");
        message->show();
        progress->show();
        is_installing = true;
        run({"install", "--yes", file}, [this](const QByteArray &) { installed("Installed."); });
    }

    void installed(const QString &text) {
        is_installing = false;
        is_installed = true;
        progress->hide();
        const bool has_window = about["opens"] == "windows";
        message->setText(has_window ? text + " It's in the menu."
                                    : text + " Type " + about["name"] + " in a terminal to start it.");
        message->show();
        close_button->setText("Close");
        close_button->show();
        main_button->setText("Open");
        main_button->setVisible(has_window);
        (has_window ? main_button : close_button)->setFocus();
    }

    const QString file;
    QHash<QString, QString> about;
    bool is_installing = false;
    bool is_installed = false;
    QLabel *picture = new QLabel;
    QLabel *title = new QLabel;
    QLabel *summary = new QLabel;
    QLabel *origin = new QLabel;
    QLabel *message = new QLabel;
    QProgressBar *progress = new QProgressBar;
    QPushButton *close_button = new QPushButton("Cancel");
    QPushButton *main_button = new QPushButton("Install");
};

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    app.setDesktopFileName("install-hatpak");
    if (app.arguments().size() != 2) {
        qWarning("Usage: install-hatpak FILE.hatpak");
        return 2;
    }
    Window window(app.arguments().at(1));
    window.show();
    return app.exec();
}
