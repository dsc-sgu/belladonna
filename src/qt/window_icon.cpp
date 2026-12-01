#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>

extern "C" void belladona_set_window_icon()
{
    QGuiApplication::setWindowIcon(QIcon(QStringLiteral(":/belladona/coin_purse.svg")));
}
