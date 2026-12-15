import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ColumnLayout {
    id: root
    required property var dashboard
    readonly property var report: dashboard.report
    spacing: 12

    // Не переводим десятичную строку в JS Number: значения могут быть точнее double.
    function formatAmount(amount: string): string {
        const parts = amount.split(".")
        const locale = Qt.locale()
        const whole = parts[0].replace(/\B(?=(\d{3})+(?!\d))/g, locale.groupSeparator)
        return whole + locale.decimalPoint + (parts[1] ?? "").padEnd(2, "0")
    }

    Label {
        text: qsTr("Покупки")
        font.pointSize: 20
        font.bold: true
    }
    Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        text: qsTr("Выписки Т-Банка, Ozon Банка и архивы ФНС положите в папки tbank, ozon и fns в каталоге %1").arg(root.dashboard.raw)
    }
    RowLayout {
        Button {
            text: qsTr("Импортировать")
            enabled: !root.dashboard.busy
            onClicked: root.dashboard.refresh(true)
        }
        Button {
            text: qsTr("Обновить отчёт")
            enabled: !root.dashboard.busy
            onClicked: root.dashboard.refresh(false)
        }
        BusyIndicator { running: root.dashboard.busy; visible: running }
    }
    Label {
        Layout.fillWidth: true
        visible: text.length > 0
        text: root.dashboard.notice
        textFormat: Text.PlainText
        wrapMode: Text.Wrap
    }
    Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        text: qsTr("Движений: %1 · Чеков: %2 · Расхождений: %3")
              .arg(root.report.movements ?? 0).arg(root.report.receipts ?? 0).arg(root.report.unreconciled ?? 0)
    }
    TabBar {
        id: tabs
        Layout.fillWidth: true
        TabButton { text: qsTr("Классы позиций") }
        TabButton { text: qsTr("MCC") }
        TabButton { text: qsTr("Категории") }
    }
    ListView {
        id: totals
        Layout.fillWidth: true
        Layout.fillHeight: true
        clip: true
        reuseItems: true
        model: [root.report.by_class, root.report.by_mcc, root.report.by_category][tabs.currentIndex] ?? []
        ScrollBar.vertical: ScrollBar {}
        delegate: RowLayout {
            id: total
            required property var modelData
            width: ListView.view.width
            Label {
                Layout.fillWidth: true
                text: total.modelData.group ?? qsTr("Не указано")
                textFormat: Text.PlainText
                elide: Text.ElideRight
            }
            Label {
                text: root.formatAmount(total.modelData.spent) + " " + total.modelData.currency
                textFormat: Text.PlainText
            }
        }
    }
}
