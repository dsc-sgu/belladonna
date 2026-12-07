import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Pane {
    id: page
    required property var desktop
    required property var expensesModel
    property int serial: 0
    property string requestId: ""
    property var report: ({expenses: [], total_cents: 0})
    property var current: null
    property var candidates: []
    property var owners: []
    readonly property bool anytypeAvailable: (desktop.snapshot?.providers || []).some(row => row.key === "anytype")
    property var document: null
    signal linkPurchaseRequested(var document)
    readonly property var receipt: document ? document.receipt : null
    readonly property var electronicSettlement: document
        ? document.settlements.find(settlement => settlement.method === "electronic") : null
    property string status: ""

    function request(action, body) {
        requestId = "expenses-" + (++serial) + "-" + action
        status = ""
        desktop.command(requestId, action, body)
    }

    function load() {
        request("report", {from: from.text || null, to: to.text || null})
    }

    function money(cents) {
        return qsTr("%1 ₽").arg(Number(cents / 100).toLocaleString(Qt.locale("ru_RU"), "f", 2))
    }

    onVisibleChanged: {
        if (visible)
            load()
    }

    Connections {
        target: page.desktop
        function onReply(request, data, error) {
            if (request !== page.requestId)
                return
            page.status = error
            if (error)
                return
            if (request.endsWith("-report"))
                page.report = data
            else if (request.endsWith("-matches"))
                page.candidates = data
            else if (request.endsWith("-owners"))
                page.owners = data
            else if (request.endsWith("-receipt"))
                page.document = data
            else if (request.endsWith("-confirm_match")) {
                details.close()
                page.load()
            } else if (request.endsWith("-assign_owner")) {
                page.status = qsTr("Владелец поля сохранён")
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        RowLayout {
            TextField { id: from; placeholderText: qsTr("С даты, ГГГГ-ММ-ДД") }
            TextField { id: to; placeholderText: qsTr("По дату, ГГГГ-ММ-ДД") }
            Button { text: qsTr("Обновить"); onClicked: page.load() }
            Label { text: qsTr("Всего · %1").arg(page.money(page.report.total_cents)); Layout.fillWidth: true }
        }
        Label { visible: page.status !== ""; text: page.status; wrapMode: Text.Wrap; Layout.fillWidth: true }
        RowLayout {
            visible: (page.report.unallocated_receipts || []).length > 0
            Label { text: qsTr("Чеки без позиций") }
            ComboBox {
                id: unallocated
                Layout.fillWidth: true
                model: (page.report.unallocated_receipts || []).map(row => ({
                    id: row.id, display: row.occurred_at.substring(0, 10) + " · " +
                        (row.store_name || "") + " · " + page.money(row.reported_total_cents)
                }))
                valueRole: "id"
                textRole: "display"
            }
            Button {
                text: qsTr("Открыть чек")
                enabled: unallocated.currentIndex >= 0
                onClicked: {
                    page.current = null
                    page.document = null
                    page.owners = []
                    page.candidates = []
                    details.open()
                    page.request("receipt", {id:unallocated.currentValue})
                }
            }
        }
        HorizontalHeaderView {
            Layout.fillWidth: true
            syncView: table
            model: [qsTr("Дата"), qsTr("Назначение"), qsTr("Категория"), qsTr("Сумма")]
        }
        TableView {
            id: table
            objectName: "expensesTable"
            Layout.fillWidth: true
            Layout.fillHeight: true
            model: page.expensesModel
            clip: true
            columnSpacing: 4
            rowSpacing: 2
            columnWidthProvider: function (column) {
                return [110, Math.max(130, table.width - 394), 150, 110][column]
            }
            onWidthChanged: forceLayout()
            ScrollBar.vertical: ScrollBar {}
            delegate: TableViewDelegate {
                id: expenseCell
                onClicked: {
                    page.current = page.report.expenses[expenseCell.row]
                    page.candidates = []
                    page.owners = []
                    page.document = null
                    details.open()
                }
            }
        }
    }

    ModalDialog {
        id: details
        width: Math.min(560, parent.width - 35)
        title: page.current ? page.current.title : qsTr("Чек")
        standardButtons: Dialog.Close
        contentItem: ColumnLayout {
            Label {
                text: page.current ? page.current.expense_date + " · " + page.money(page.current.amount_cents) : ""
            }
            Label { text: page.current ? (page.current.note || "") : ""; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Button {
                visible: page.current && page.current.receipt_id !== null
                objectName: "showReceiptButton"
                text: qsTr("Показать чек")
                onClicked: page.request("receipt", {id:page.current.receipt_id})
            }
            Label {
                visible: page.receipt !== null
                text: page.receipt ? (page.receipt.store_name || "") + " · " + page.money(page.receipt.reported_total_cents) +
                    (page.receipt.item_total_cents == null ? "\n" + qsTr("Позиции пока недоступны") : "") : ""
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
            Button {
                visible: !!page.document
                text: qsTr("Связать с покупкой")
                onClicked: {
                    details.close()
                    page.linkPurchaseRequested(page.document)
                }
            }
            Label {
                objectName: "receiptSettlement"
                visible: !!page.electronicSettlement
                text: page.electronicSettlement
                    ? qsTr("Безналичная оплата: %1").arg(page.money(page.electronicSettlement.amount_minor)) : ""
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
            Button {
                visible: page.current && page.current.receipt_id === null
                text: qsTr("Найти позицию чека")
                onClicked: page.request("matches", {id:page.current.id})
            }
            Repeater {
                model: page.candidates
                Button {
                    required property var modelData
                    text: qsTr("Подтвердить · %1 · %2").arg(modelData.title).arg(modelData.expense_date)
                    onClicked: page.request("confirm_match", {manual:page.current.id, position:modelData.id})
                }
            }
            RowLayout {
                visible: page.current !== null && page.anytypeAvailable
                ComboBox {
                    id: field
                    textRole: "name"
                    valueRole: "key"
                    model: [{key:"note",name:qsTr("Заметка")},{key:"category_id",name:qsTr("Категория")}]
                }
                Button {
                    text: qsTr("Выбрать владельца поля")
                    onClicked: page.request("owners", {id:page.current.id, field:field.currentValue})
                }
            }
            Repeater {
                model: page.owners
                Button {
                    required property var modelData
                    text: modelData.name
                    onClicked: page.request("assign_owner", {id:page.current.id,field:field.currentValue,connection:modelData.connection_id})
                }
            }
            Label { visible: page.status !== ""; text: page.status; wrapMode: Text.Wrap; Layout.fillWidth: true }
        }
    }
}
