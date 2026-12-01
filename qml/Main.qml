import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ApplicationWindow {
    id: window
    required property var desktop
    width: 900
    height: 630
    minimumWidth: 620
    minimumHeight: 420
    visible: true
    title: qsTr("Белладона")

    header: TabBar {
        id: tabs
        TabButton { text: qsTr("Синхронизация") }
        TabButton { text: qsTr("Расходы") }
    }

    StackLayout {
        anchors.fill: parent
        currentIndex: tabs.currentIndex
        SyncPage { desktop: window.desktop }
        ExpensesPage { desktop: window.desktop }
    }

    Timer {
        interval: 800
        running: true
        repeat: true
        onTriggered: {
            if (window.desktop.take_activation()) {
                tabs.currentIndex = 0
                window.show()
                window.raise()
                window.requestActivate()
            }
            window.desktop.refresh()
        }
    }
}
