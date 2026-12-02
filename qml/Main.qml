import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ApplicationWindow {
    id: window
    required property var desktop
    required property var connectionsModel
    required property var expensesModel
    width: 900
    height: 630
    minimumWidth: 620
    minimumHeight: 420
    flags: Qt.Window | Qt.WindowTitleHint | Qt.WindowSystemMenuHint
           | Qt.WindowMinMaxButtonsHint | Qt.WindowCloseButtonHint
    visible: true
    title: qsTr("Белладона")

    header: TabBar {
        id: tabs
        TabButton { text: qsTr("Синхронизация") }
        TabButton { text: qsTr("Расходы") }
        TabButton { text: qsTr("Покупки и погашение") }
        TabButton { text: qsTr("Книга") }
    }

    StackLayout {
        anchors.fill: parent
        currentIndex: tabs.currentIndex
        SyncPage {
            desktop: window.desktop
            connectionsModel: window.connectionsModel
            onBankResultRequested: connection => {
                ledger.showBankResult(connection)
                tabs.currentIndex = 3
            }
        }
        ExpensesPage {
            desktop: window.desktop
            expensesModel: window.expensesModel
            onLinkPurchaseRequested: document => {
                economy.openDocument(document)
                tabs.currentIndex = 2
            }
        }
        EconomyPage { id: economy; desktop: window.desktop }
        LedgerPage { id: ledger; desktop: window.desktop }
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
