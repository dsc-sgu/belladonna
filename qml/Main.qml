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
        TabButton { id: syncTab; text: qsTr("Синхронизация") }
        TabButton { text: qsTr("Расходы") }
        TabButton { id: purchasesTab; text: qsTr("Покупки") }
        TabButton { id: paymentsTab; text: qsTr("Оплаты") }
        TabButton { id: ledgerTab; text: qsTr("Книга") }
    }

    StackLayout {
        anchors.fill: parent
        currentIndex: [
            sync.StackLayout.index, expenses.StackLayout.index, economy.StackLayout.index,
            economy.StackLayout.index, ledger.StackLayout.index
        ][tabs.currentIndex] ?? 0
        SyncPage {
            id: sync
            desktop: window.desktop
            connectionsModel: window.connectionsModel
            onBankResultRequested: connection => {
                ledger.showBankResult(connection)
                tabs.setCurrentIndex(ledgerTab.TabBar.index)
            }
        }
        ExpensesPage {
            id: expenses
            desktop: window.desktop
            expensesModel: window.expensesModel
            onLinkPurchaseRequested: document => {
                economy.openDocument(document)
                tabs.setCurrentIndex(purchasesTab.TabBar.index)
            }
        }
        EconomyPage {
            id: economy
            desktop: window.desktop
            showPayments: tabs.currentIndex === paymentsTab.TabBar.index
            onBankEntryRequested: entryId => {
                tabs.setCurrentIndex(ledgerTab.TabBar.index)
                ledger.showBankEntry(entryId)
            }
        }
        LedgerPage { id: ledger; desktop: window.desktop }
    }

    Timer {
        interval: 800
        running: true
        repeat: true
        onTriggered: {
            if (window.desktop.take_activation()) {
                tabs.setCurrentIndex(syncTab.TabBar.index)
                window.show()
                window.raise()
                window.requestActivate()
            }
            window.desktop.refresh()
        }
    }
}
