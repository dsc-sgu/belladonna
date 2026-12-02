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
    property var recognitionAccounts: []
    readonly property string mode: action.currentValue || "reserve"
    readonly property var advance: balances.advances.find(row => row.id === advanceId) || null
    readonly property var eligiblePayments: balances.payments.filter(row => row.remaining_minor > 0 &&
        (mode === "reserve" || (advance && row.direction !== advance.direction && row.currency_code === advance.currency_code)))
    readonly property var eligibleObligations: balances.obligations.filter(row => advance &&
        row.counterparty_id === advance.counterparty_id && row.currency_code === advance.currency_code &&
        row.remaining_minor > 0 && row.direction === (advance.direction === "outgoing" ? "payable" : "receivable"))
    readonly property var reservePayment: eligiblePayments[paymentChoice.currentIndex] || null
    readonly property var accountChoices: recognitionAccounts.filter(row => {
        if (row.account_role || !row.accounting_start_date)
            return false
        if (mode === "reserve")
            return row.account_type === (reservePayment?.direction === "incoming" ? "liability" : "asset")
        return row.id !== advance?.advance_account_id
            && ["asset", "liability", advance?.direction === "incoming" ? "income" : "expense"].includes(row.account_type)
    })

    function request(command, args) {
        pending = "advance-panel-" + (++serial) + "-" + command
        notice = ""
        desktop.command(pending, command, args)
    }

    function reload() {
        request("economy_advance_state", {})
    }

    function loadRecognitionAccounts() {
        recognitionAccounts = []
        const book = mode === "reserve" ? bookChoice.currentValue : (mode === "apply" ? advance?.book_id : "")
        if (book)
            request("economy_advance_accounts", {book:book})
    }

    function submit() {
        if (mode === "reserve") {
            const payment = reservePayment
            if (payment && party.currentValue)
                request("economy_advance_reserve", {payment:payment.id, payment_revision:String(payment.revision),
                    counterparty:party.currentValue, amount_minor:amount.text,
                    recognition:bookChoice.currentValue ? {book_id:bookChoice.currentValue, account_id:recognitionChoice.currentValue} : null})
        } else if (mode === "apply" && advance) {
            const debt = eligibleObligations[obligation.currentIndex]
            if (debt)
                request("economy_advance_apply", {advance:advance.id, advance_revision:String(advance.revision),
                    obligation:debt.id, obligation_revision:String(debt.revision),
                    applied_on:date.text, amount_minor:amount.text,
                    recognition_account_id:advance.book_id ? recognitionChoice.currentValue : null})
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
                panel.loadRecognitionAccounts()
            } else if (request.endsWith("-economy_advance_accounts")) {
                panel.recognitionAccounts = value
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
            onActivated: {
                panel.result = null
                panel.loadRecognitionAccounts()
            }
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
        onActivated: {
            panel.advanceId = currentValue
            panel.loadRecognitionAccounts()
        }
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
        visible: panel.mode === "reserve" || (panel.mode === "apply" && !!panel.advance?.book_id)
        Layout.fillWidth: true
        ComboBox {
            id: bookChoice
            visible: panel.mode === "reserve"
            enabled: !panel.pending
            Layout.fillWidth: true
            model: [{id:"", name:qsTr("Учесть без проводки")}].concat(panel.balances.books || [])
            textRole: "name"
            valueRole: "id"
            onActivated: panel.loadRecognitionAccounts()
            Accessible.name: qsTr("Книга для аванса")
        }
        ComboBox {
            id: recognitionChoice
            visible: panel.mode === "reserve" ? !!bookChoice.currentValue : !!panel.advance?.book_id
            enabled: !panel.pending
            Layout.fillWidth: true
            model: panel.accountChoices
            textRole: "name"
            valueRole: "id"
            Accessible.name: panel.mode === "reserve" ? qsTr("Счёт аванса") : qsTr("Счёт зачёта аванса")
        }
    }
    RowLayout {
        TextField { id: amount; objectName: "advanceAmount"; Layout.fillWidth: true; inputMethodHints: Qt.ImhDigitsOnly; placeholderText: qsTr("Сумма в копейках") }
        Button {
            text: qsTr("Подтвердить")
            enabled: !panel.pending && !!amount.text && (panel.mode === "reserve"
                ? !!paymentChoice.currentValue && !!party.currentValue && (!bookChoice.currentValue || !!recognitionChoice.currentValue)
                : !!panel.advance && (panel.mode === "apply"
                    ? !!obligation.currentValue && !!date.text && (!panel.advance.book_id || !!recognitionChoice.currentValue)
                    : !!paymentChoice.currentValue))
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
