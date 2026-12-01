#include <QtCore/QFile>
#include <QtCore/QLibraryInfo>
#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>

extern "C" void belladona_set_window_icon()
{
    QGuiApplication::setWindowIcon(QIcon(QStringLiteral(":/belladona/coin_purse.svg")));
}

extern "C" void belladona_select_kde_style()
{
#ifdef Q_OS_LINUX
    const auto desktops = qgetenv("XDG_CURRENT_DESKTOP").toLower().split(':');
    if (!desktops.contains("kde") || qEnvironmentVariableIsSet("QT_QUICK_CONTROLS_STYLE"))
        return;

    const auto path = QLibraryInfo::path(QLibraryInfo::QmlImportsPath);
    if (QFile::exists(path + QStringLiteral("/org/kde/desktop/qmldir")))
        qputenv("QT_QUICK_CONTROLS_STYLE", "org.kde.desktop");
#endif
}
