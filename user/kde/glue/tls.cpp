// HTTPS for programs with Qt, by the same Mbed TLS that `wget` and `curl` here use. Qt itself
// only knows OpenSSL and what Windows and macOS have.
//
// Certificates that something looks at come from Qt's own reader for them. Whether to trust a
// server is up to Mbed TLS alone, and no program can turn that off.
// Qt's own headers need its keywords, which KDE's settings turn off.
#undef QT_NO_KEYWORDS

#include <QtCore/QCoreApplication>
#include <QtCore/QUrl>
#include <QtCore/QVarLengthArray>
#include <QtNetwork/QSslSocket>
#include <QtNetwork/private/qsslsocket_p.h>
#include <QtNetwork/private/qtlsbackend_p.h>
extern "C" {
#include <tls.h>
}

using namespace Qt::StringLiterals;

namespace {

class Connection final : public QTlsPrivate::TlsCryptograph {
public:
    ~Connection() override { forget(); }

    void init(QSslSocket *socket, QSslSocketPrivate *inside) override {
        q = socket;
        d = inside;
        forget();
    }

    QList<QSslError> tlsErrors() const override { return {}; }
    QSslCipher sessionCipher() const override { return {}; }
    QSsl::SslProtocol sessionProtocol() const override { return QSsl::UnknownProtocol; }

    void startServerEncryption() override {
        setErrorAndEmit(d, QAbstractSocket::SslInternalError,
                        QStringLiteral("Only a client can use TLS here"));
    }

    void startClientEncryption() override {
        forget();
        QString name = d->verificationName();
        if (name.isEmpty())
            name = q->peerName();
        // Without one, nobody could tell whose certificate it is.
        if (name.isEmpty()) {
            setErrorAndEmit(d, QAbstractSocket::SslHandshakeFailedError,
                            QStringLiteral("The server has no name to check its certificate for"));
            d->plainTcpSocket()->disconnectFromHost();
            return;
        }
        tls = tls_client();
        if (!tls || tls_connect_cbs(tls, receive, send, this, QUrl::toAce(name).constData()) < 0)
            return fail(QAbstractSocket::SslInternalError);
        transmit();
    }

    void continueHandshake() override {}

    void transmit() override {
        if (!tls || (!d->plainTcpSocket()->isValid() && !d->plainTcpSocket()->bytesAvailable()))
            return;
        if (!is_encrypted && !shake_hands())
            return;
        send_waiting();
        receive_waiting();
    }

    void disconnectFromHost() override {
        if (tls && d->plainTcpSocket()->isValid())
            tls_close(tls);
        forget();
        d->plainTcpSocket()->disconnectFromHost();
    }

    void disconnected() override {
        d->setEncrypted(false);
        // What came before the end can still be read.
        if (d->plainTcpSocket()->bytesAvailable() <= 0)
            forget();
    }

private:
    static ssize_t receive(struct tls *, void *to, size_t size, void *self) {
        QTcpSocket *socket = static_cast<Connection *>(self)->d->plainTcpSocket();
        const qint64 got = socket->read(static_cast<char *>(to), qint64(size));
        // Qt says on its own when the connection ends.
        return got > 0 ? got : got == 0 ? TLS_WANT_POLLIN : -1;
    }

    static ssize_t send(struct tls *, const void *from, size_t size, void *self) {
        QTcpSocket *socket = static_cast<Connection *>(self)->d->plainTcpSocket();
        const qint64 sent = socket->write(static_cast<const char *>(from), qint64(size));
        return sent > 0 ? sent : sent == 0 ? TLS_WANT_POLLOUT : -1;
    }

    static bool must_wait(ssize_t result) {
        return result == TLS_WANT_POLLIN || result == TLS_WANT_POLLOUT;
    }

    void forget() {
        if (tls)
            tls_free(tls);
        tls = nullptr;
        is_encrypted = false;
    }

    void fail(QAbstractSocket::SocketError kind) {
        const QString why = tls ? QString::fromUtf8(tls_error(tls)) : QStringLiteral("out of memory");
        forget();
        setErrorAndEmit(d, kind, why);
        d->plainTcpSocket()->disconnectFromHost();
    }

    /// Whether that's done.
    bool shake_hands() {
        const int result = tls_handshake(tls);
        if (must_wait(result))
            return false;
        if (result < 0) {
            fail(QAbstractSocket::SslHandshakeFailedError);
            return false;
        }
        is_encrypted = true;
        d->setEncrypted(true);
        // Mbed TLS wasn't told about HTTP/2.
        QTlsBackend::setAlpnStatus(d, QSslConfiguration::NextProtocolNegotiationNone);
        QTlsBackend::setNegotiatedProtocol(d, {});
        Q_EMIT q->encrypted();
        if (tls && d->isAutoStartingHandshake() && d->isPendingClose()) {
            d->setPendingClose(false);
            q->disconnectFromHost();
        }
        return tls;
    }

    void send_waiting() {
        auto &waiting = d->tlsWriteBuffer();
        qint64 all = 0;
        while (tls && waiting.nextDataBlockSize() > 0) {
            const ssize_t sent = tls_write(tls, waiting.readPointer(), size_t(waiting.nextDataBlockSize()));
            if (must_wait(sent))
                break;
            if (sent <= 0)
                return fail(QAbstractSocket::SslInternalError);
            waiting.free(sent);
            all += sent;
        }
        if (all == 0)
            return;
        // Whoever hears this may write more, and that comes back here.
        bool &is_telling = d->tlsEmittedBytesWritten();
        if (!is_telling) {
            is_telling = true;
            Q_EMIT q->bytesWritten(all);
            is_telling = false;
        }
        Q_EMIT q->channelBytesWritten(0, all);
    }

    void receive_waiting() {
        auto &buffer = d->tlsBuffer();
        QVarLengthArray<char, 16384> data(16384);
        // Whoever hears about new data may end the connection.
        while (tls && (!d->maxReadBufferSize() || buffer.size() < d->maxReadBufferSize())) {
            const ssize_t got = tls_read(tls, data.data(), size_t(data.size()));
            if (must_wait(got))
                return;
            if (got < 0)
                return fail(QAbstractSocket::SslInternalError);
            if (got == 0) {
                forget();
                setErrorAndEmit(d, QAbstractSocket::RemoteHostClosedError,
                                QSslSocket::tr("The TLS/SSL connection has been closed"));
                d->plainTcpSocket()->disconnectFromHost();
                return;
            }
            buffer.append(data.constData(), got);
            if (bool *has_told = d->readyReadPointer())
                *has_told = true;
            Q_EMIT q->readyRead();
            Q_EMIT q->channelReadyRead(0);
        }
    }

    QSslSocket *q = nullptr;
    QSslSocketPrivate *d = nullptr;
    struct tls *tls = nullptr;
    bool is_encrypted = false;
};

class Backend final : public QTlsBackend {
public:
    explicit Backend(const QTlsBackend *reader) : reader(reader) {}

    QString backendName() const override { return u"mbedtls"_s; }
    QList<QSsl::SslProtocol> supportedProtocols() const override {
        return {QSsl::TlsV1_2, QSsl::TlsV1_2OrLater, QSsl::TlsV1_3, QSsl::TlsV1_3OrLater,
                QSsl::SecureProtocols, QSsl::AnyProtocol};
    }
    QList<QSsl::SupportedFeature> supportedFeatures() const override { return {}; }
    QList<QSsl::ImplementedClass> implementedClasses() const override {
        return {QSsl::ImplementedClass::Certificate, QSsl::ImplementedClass::Socket};
    }
    QTlsPrivate::TlsCryptograph *createTlsCryptograph() const override { return new Connection; }
    // Mbed TLS reads those itself.
    QList<QSslCertificate> systemCaCertificates() const override { return {}; }

    QTlsPrivate::X509Certificate *createCertificate() const override {
        return reader->createCertificate();
    }
    QTlsPrivate::X509PemReaderPtr X509PemReader() const override { return reader->X509PemReader(); }
    QTlsPrivate::X509DerReaderPtr X509DerReader() const override { return reader->X509DerReader(); }

private:
    const QTlsBackend *reader;
};

void add_backend() {
    // Qt only looks for its own if there is none yet, so this has to ask for that first.
    if (const QTlsBackend *reader = QTlsBackend::findBackend(u"cert-only"_s))
        new Backend(reader);
    else
        qWarning("Qt's reader for certificates isn't in this program, so it can't use https");
}

} // namespace

Q_COREAPP_STARTUP_FUNCTION(add_backend)
