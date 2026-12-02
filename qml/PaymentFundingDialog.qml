import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ModalDialog {
    id: dialog
    required property var desktop
    required property real hostWidth
    property int serial: 0
    property string pending: ""
    property string notice: ""
    property string paymentId: ""
    property var payment: null
    property var funding: null
    property var books: []
    property var accounts: []
    property var bankChoices: []
    property var counterparties: []
    readonly property string instrument: kind.currentValue || "cash"
    signal changed(string payment)

    width: Math.min(575, hostWidth - 24)
    title: paymentId ? qsTr("Денежный источник платежа") : qsTr("Новый платёж")
    standardButtons: Dialog.Close

    function start(id) {
        paymentId = id || ""
        payment = null
        funding = null
        books = []
        accounts = []
        bankChoices = []
        counterparties = []
        notice = ""
        date.text = Qt.formatDate(new Date(), "yyyy-MM-dd")
        amount.clear()
        wallet.clear()
        kind.currentIndex = 0
        open()
        if (paymentId)
            request("economy_payment_state", {})
    }

    function request(action, args) {
        pending = "payment-funding-" + (++serial) + "-" + action
        notice = ""
        desktop.command(pending, action, Object.assign({
            payment:paymentId, revision:payment ? String(payment.revision) : ""
        }, args))
    }

    function saveFunding() {
        const value = {kind:instrument}
        if (instrument === "wallet")
            value.wallet_name = wallet.text
        else if (instrument === "bank")
            value.bank_account_id = bank.currentValue
        else if (instrument === "third_party")
            value.counterparty_id = counterparty.currentValue
        request("economy_payment_set_funding", {funding:value})
    }

    Connections {
        target: dialog.desktop
        function onReply(request, value, error) {
            if (request !== dialog.pending)
                return
            dialog.pending = ""
            if (error) {
                dialog.notice = error
                return
            }
            if (request.endsWith("-economy_payment_state")) {
                dialog.payment = value.payment
                dialog.funding = value.funding
                dialog.books = value.books
                dialog.counterparties = value.counterparties
                const byAccount = new Map()
                for (const row of value.bank_entries) {
                    byAccount.set(row.bank_account_id, {
                        id:row.bank_account_id,
                        title:qsTr("По строке %1 · %2").arg(row.accounting_date).arg(row.counterparty_name || row.external_key)
                    })
                }
                dialog.bankChoices = Array.from(byAccount.values())
                kind.currentIndex = value.funding ? kind.model.findIndex(row => row.id === value.funding.kind) : 0
                wallet.text = value.funding && value.funding.wallet_name ? value.funding.wallet_name : ""
                if (bank.model.length)
                    bank.currentIndex = value.funding && value.funding.bank_account_id
                        ? bank.model.findIndex(row => row.id === value.funding.bank_account_id) : 0
            } else if (request.endsWith("-economy_payment_accounts")) {
                dialog.accounts = value.filter(row => row.accounting_start_date &&
                    (row.account_type === "asset" || row.account_type === "liability"))
            } else {
                if (request.endsWith("-economy_payment_record"))
                    dialog.paymentId = value.id
                if (request.endsWith("-economy_payment_post")) {
                    dialog.changed(dialog.paymentId)
                    dialog.close()
                } else {
                    dialog.changed(dialog.paymentId)
                    dialog.request("economy_payment_state", {})
                }
            }
        }
    }

    contentItem: ColumnLayout {
        ColumnLayout {
            visible: !dialog.paymentId
            Layout.fillWidth: true
            TextField { id: date; Layout.fillWidth: true; placeholderText: qsTr("Дата оплаты, ГГГГ-ММ-ДД") }
            TextField { id: amount; Layout.fillWidth: true; placeholderText: qsTr("Сумма в копейках"); inputMethodHints: Qt.ImhDigitsOnly }
            ComboBox {
                id: direction
                model: [{id:"outgoing", title:qsTr("Списание")}, {id:"incoming", title:qsTr("Поступление")}]
                textRole: "title"
                valueRole: "id"
            }
            Button {
                text: qsTr("Сохранить платёж")
                enabled: !dialog.pending && !!date.text && !!amount.text
                onClicked: dialog.request("economy_payment_record", {paid_on:date.text, amount_minor:amount.text, direction:direction.currentValue})
            }
        }
        ColumnLayout {
            visible: !!dialog.payment
            Layout.fillWidth: true
            Label {
                visible: !!dialog.payment && !dialog.funding
                text: qsTr("Источник средств пока неизвестен")
            }
            ComboBox {
                id: kind
                Layout.fillWidth: true
                model: [{id:"cash", title:qsTr("Наличные")}, {id:"wallet", title:qsTr("Кошелёк")},
                    {id:"bank", title:qsTr("Банковский счёт")}, {id:"third_party", title:qsTr("Средства контрагента")}]
                textRole: "title"
                valueRole: "id"
            }
            TextField { id: wallet; visible: dialog.instrument === "wallet"; Layout.fillWidth: true; placeholderText: qsTr("Название кошелька") }
            ComboBox {
                id: bank
                visible: dialog.instrument === "bank"
                Layout.fillWidth: true
                model: dialog.bankChoices
                textRole: "title"
                valueRole: "id"
                Accessible.name: qsTr("Банковский счёт")
            }
            ComboBox {
                id: counterparty
                visible: dialog.instrument === "third_party"
                Layout.fillWidth: true
                model: dialog.counterparties
                textRole: "name"
                valueRole: "id"
                Accessible.name: qsTr("Контрагент")
            }
            Button { text: qsTr("Сохранить источник"); enabled: !dialog.pending; onClicked: dialog.saveFunding() }
            RowLayout {
                visible: !!dialog.funding && dialog.funding.kind !== "third_party"
                ComboBox {
                    id: book
                    Layout.fillWidth: true
                    model: [{id:"", name:qsTr("Выберите книгу")}].concat(dialog.books)
                    textRole: "name"
                    valueRole: "id"
                    onActivated: {
                        dialog.accounts = []
                        if (currentValue)
                            dialog.request("economy_payment_accounts", {book:currentValue})
                    }
                    Accessible.name: qsTr("Книга")
                }
                ComboBox {
                    id: money
                    Layout.fillWidth: true
                    model: dialog.accounts
                    textRole: "name"
                    valueRole: "id"
                    Accessible.name: qsTr("Денежный счёт книги")
                }
                Button {
                    text: qsTr("Провести денежную сторону")
                    enabled: !dialog.pending && !!book.currentValue && !!money.currentValue
                    onClicked: dialog.request("economy_payment_post", {book:book.currentValue, account:money.currentValue})
                }
            }
        }
        Label { visible: !!dialog.notice; text: dialog.notice; Layout.fillWidth: true; wrapMode: Text.Wrap }
    }
}
