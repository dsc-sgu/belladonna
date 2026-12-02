import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ColumnLayout {
    id: panel
    required property var desktop
    property int serial: 0
    property string pending: ""
    property string notice: ""
    property var balances: ({advances:[], counterparties:[], payments:[], obligations:[]})
    property var result: null
    property string advanceId: ""
    readonly property string mode: action.currentValue || "reserve"
    readonly property var advance: balances.advances.find(row => row.id === advanceId) || null
    readonly property var eligiblePayments: balances.payments.filter(row => row.remaining_minor > 0 &&
        (mode === "reserve" || (advance && row.direction !== advance.direction && row.currency_code === advance.currency_code)))
    readonly property var eligibleObligations: balances.obligations.filter(row => advance &&
        row.counterparty_id === advance.counterparty_id && row.currency_code === advance.currency_code &&
        row.remaining_minor > 0 && row.direction === (advance.direction === "outgoing" ? "payable" : "receivable"))

    function request(command, args) {
        pending = "advance-panel-" + (++serial) + "-" + command
        notice = ""
        desktop.command(pending, command, args)
    }

    function reload() {
        request("economy_advance_state", {})
    }

    function submit() {
        if (mode === "reserve") {
            const payment = eligiblePayments[paymentChoice.currentIndex]
            if (payment && party.currentValue)
                request("economy_advance_reserve", {payment:payment.id, payment_revision:String(payment.revision),
                    counterparty:party.currentValue, amount_minor:amount.text})
        } else if (mode === "apply" && advance) {
            const debt = eligibleObligations[obligation.currentIndex]
            if (debt)
                request("economy_advance_apply", {advance:advance.id, advance_revision:String(advance.revision),
                    obligation:debt.id, obligation_revision:String(debt.revision),
                    applied_on:date.text, amount_minor:amount.text})
        } else if (mode === "refund" && advance) {
            const payment = eligiblePayments[paymentChoice.currentIndex]
            if (payment)
                request("economy_advance_refund", {advance:advance.id, advance_revision:String(advance.revision),
                    payment:payment.id, payment_revision:String(payment.revision), amount_minor:amount.text})
        }
    }

    onVisibleChanged: {
        if (visible && !pending)
            reload()
    }

    Connections {
        target: panel.desktop
        function onReply(request, value, error) {
            if (request !== panel.pending)
                return
            panel.pending = ""
            if (error) {
                panel.notice = error
                return
            }
            if (request.endsWith("-economy_advance_state")) {
                panel.balances = value
                if (!panel.balances.advances.some(row => row.id === panel.advanceId))
                    panel.advanceId = panel.balances.advances.length ? panel.balances.advances[0].id : ""
            } else {
                panel.result = value
                panel.advanceId = value.advance.id
                panel.reload()
            }
        }
    }

    RowLayout {
        Layout.fillWidth: true
        ComboBox {
            id: action
            objectName: "advanceMode"
            Layout.fillWidth: true
            model: [{id:"reserve", title:qsTr("Зарезервировать аванс")}, {id:"apply", title:qsTr("Зачесть в обязательство")},
                {id:"refund", title:qsTr("Подтвердить возврат аванса")}]
            textRole: "title"
            valueRole: "id"
            enabled: !panel.pending
            onActivated: panel.result = null
            Accessible.name: qsTr("Действие с авансом")
        }
        Button { text: qsTr("Обновить авансы"); enabled: !panel.pending; onClicked: panel.reload() }
    }

    ComboBox {
        id: advanceChoice
        visible: panel.mode !== "reserve"
        enabled: !panel.pending
        Layout.fillWidth: true
        model: panel.balances.advances.map(row => ({id:row.id,
            title:qsTr("%1 · остаток %2 коп.").arg(row.paid_on).arg(row.remaining_minor)}))
        textRole: "title"
        valueRole: "id"
        currentIndex: panel.balances.advances.findIndex(row => row.id === panel.advanceId)
        onActivated: panel.advanceId = currentValue
        Accessible.name: qsTr("Аванс")
    }
    ComboBox {
        id: paymentChoice
        visible: panel.mode !== "apply"
        enabled: !panel.pending
        Layout.fillWidth: true
        model: panel.eligiblePayments.map(row => ({id:row.id,
            title:qsTr("%1 · доступно %2 коп.").arg(row.paid_on).arg(row.remaining_minor)}))
        textRole: "title"
        valueRole: "id"
        Accessible.name: qsTr("Платёж")
    }
    ComboBox {
        id: party
        visible: panel.mode === "reserve"
        enabled: !panel.pending
        Layout.fillWidth: true
        model: panel.balances.counterparties
        textRole: "name"
        valueRole: "id"
        Accessible.name: qsTr("Контрагент")
    }
    ComboBox {
        id: obligation
        visible: panel.mode === "apply"
        enabled: !panel.pending
        Layout.fillWidth: true
        model: panel.eligibleObligations.map(row => ({id:row.id,
            title:qsTr("Обязательство · остаток %1 коп.").arg(row.remaining_minor)}))
        textRole: "title"
        valueRole: "id"
        Accessible.name: qsTr("Обязательство для зачёта")
    }
    TextField { id: date; objectName: "advanceDate"; visible: panel.mode === "apply"; Layout.fillWidth: true; placeholderText: qsTr("Дата зачёта, ГГГГ-ММ-ДД") }
    RowLayout {
        TextField { id: amount; objectName: "advanceAmount"; Layout.fillWidth: true; inputMethodHints: Qt.ImhDigitsOnly; placeholderText: qsTr("Сумма в копейках") }
        Button {
            text: qsTr("Подтвердить")
            enabled: !panel.pending && !!amount.text && (panel.mode === "reserve"
                ? !!paymentChoice.currentValue && !!party.currentValue
                : !!panel.advance && (panel.mode === "apply" ? !!obligation.currentValue && !!date.text : !!paymentChoice.currentValue))
            onClicked: panel.submit()
        }
    }
    Label {
        visible: !!panel.result
        text: panel.result ? qsTr("Остаток аванса: %1 коп.").arg(panel.result.advance.remaining_minor) : ""
    }
    Label {
        visible: !!panel.result && !!panel.result.obligation
        text: visible ? qsTr("Остаток обязательства: %1 коп.").arg(panel.result.obligation.remaining_minor) : ""
    }
    Label { visible: !!panel.notice; text: panel.notice; Layout.fillWidth: true; wrapMode: Text.Wrap }
    Item { Layout.fillHeight: true }
}
