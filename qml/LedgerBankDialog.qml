import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ModalDialog {
    id: dialog
    required property var desktop
    required property string bookId
    required property var accounts
    required property var bankEntries
    required property real hostWidth
    required property real hostHeight
    property var operation: null
    property var matches: []
    readonly property var selectedMatch: matches.find(row => row.manual_transaction_id === matchChoice.currentValue) || null
    property var origins: []
    property var cards: []
    property var allocations: []
    property var transfer: null
    property var extensionPreview: null
    property var periodIds: []
    property string cardId: ""
    property string pending: ""
    property string notice: ""
    property int serial: 0
    signal changed()

    width: Math.min(720, hostWidth - 24)
    height: Math.min(570, hostHeight - 24)
    title: qsTr("Строка выписки")
    standardButtons: Dialog.Close

    function start(entry) {
        operation = entry
        cardId = entry.bank_card_id || ""
        matches = []
        origins = []
        cards = []
        allocations = []
        transfer = null
        extensionPreview = null
        periodIds = []
        accounting.reset()
        sections.currentIndex = 0
        open()
        request("ledger_bank_review", {})
    }

    function request(action, args) {
        if (!operation)
            return
        pending = "bank-row-" + (++serial) + "-" + action
        notice = ""
        desktop.command(pending, action, Object.assign({
            book:bookId, entry:operation.id, bank_account:operation.bank_account_id
        }, args))
    }

    function resolve(decision) {
        if (!selectedMatch)
            return
        const args = {transaction:selectedMatch.manual_transaction_id, decision:decision}
        if (selectedMatch.manual_payment_id) {
            args.review = {
                decision:decision,
                manual_payment_revision:selectedMatch.manual_payment_revision,
                bank_payment_revision:selectedMatch.bank_payment_revision
            }
        }
        request("ledger_bank_resolve", args)
    }

    function money(amount) {
        return qsTr("%1 ₽").arg((Number(amount || 0) / 100).toLocaleString(Qt.locale(), 'f', 2))
    }

    Connections {
        target: dialog.desktop
        function onReply(request, data, error) {
            if (request !== dialog.pending)
                return
            dialog.pending = ""
            if (error) {
                dialog.notice = error
                dialog.periodIds = data && data.period_ids ? data.period_ids : []
                return
            }
            if (request.endsWith("-ledger_bank_review")) {
                dialog.matches = data.matches
                dialog.origins = data.origins
                dialog.cards = data.cards
                dialog.allocations = data.allocations
                dialog.transfer = data.transfer || null
                if (!dialog.cards.some(card => card.id === dialog.cardId))
                    dialog.cardId = dialog.cards.length ? dialog.cards[0].id : ""
            } else if (request.endsWith("-ledger_bank_start_preview")) {
                dialog.extensionPreview = data
                dialog.periodIds = data.preview.closed_period_ids
            } else {
                dialog.periodIds = []
                if (!request.endsWith("-ledger_bank_reopen"))
                    dialog.extensionPreview = null
                if (data && data.id && request.includes("-ledger_bank_card_"))
                    dialog.cardId = data.id
                dialog.changed()
                dialog.request("ledger_bank_review", {})
            }
        }
    }

    contentItem: ColumnLayout {
        Label {
            text: dialog.operation ? qsTr("%1 · %2 · %3").arg(dialog.operation.accounting_date)
                .arg(dialog.operation.counterparty_name || dialog.operation.external_key || "")
                .arg(dialog.money(dialog.operation.signed_amount_minor)) : ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
        }
        TabBar {
            id: sections
            Layout.fillWidth: true
            TabButton { text: qsTr("Источники и сверка") }
            TabButton { text: qsTr("Проведение"); visible: !!dialog.bookId }
            TabButton { text: qsTr("Карты") }
        }
        StackLayout {
            currentIndex: sections.currentIndex
            Layout.fillWidth: true
            Layout.fillHeight: true

            ColumnLayout {
                Label {
                    visible: !!dialog.operation && (!!dialog.operation.bank_category || !!dialog.operation.mcc)
                    text: dialog.operation ? qsTr("Категория банка: %1 · MCC: %2")
                        .arg(dialog.operation.bank_category || qsTr("не указана"))
                        .arg(dialog.operation.mcc || qsTr("не указан")) : ""
                }
                Label {
                    visible: dialog.matches.length > 0
                    text: qsTr("Проверьте расхождение с ручным платежом")
                }
                ComboBox {
                    id: matchChoice
                    visible: dialog.matches.length > 0
                    Layout.fillWidth: true
                    textRole: "label"
                    valueRole: "transaction"
                    model: dialog.matches.map(row => ({transaction:row.manual_transaction_id,
                        label:qsTr("Вручную %1 · %2, выписка %3 · %4")
                            .arg(row.manual_date).arg(dialog.money(row.manual_signed_minor))
                            .arg(row.statement_date).arg(dialog.money(row.statement_signed_minor))}))
                    Accessible.name: qsTr("Ручной платёж для сравнения")
                }
                RowLayout {
                    visible: dialog.matches.length > 0
                    Button {
                        text: qsTr("Связать с платежом")
                        visible: !!dialog.selectedMatch?.manual_payment_id
                            && dialog.selectedMatch.manual_date === dialog.selectedMatch.statement_date
                            && dialog.selectedMatch.manual_signed_minor === dialog.selectedMatch.statement_signed_minor
                        enabled: !dialog.pending
                        onClicked: dialog.resolve("link")
                    }
                    Button {
                        text: qsTr("Исправить по выписке")
                        visible: !!dialog.selectedMatch && !dialog.selectedMatch.manual_payment_id
                        enabled: !dialog.pending
                        onClicked: dialog.resolve("correct")
                    }
                    Button { text: qsTr("Оставить отдельно"); enabled: !dialog.pending; onClicked: dialog.resolve("separate") }
                }
                ScrollView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    TextArea {
                        readOnly: true
                        wrapMode: TextEdit.WrapAnywhere
                        Accessible.name: qsTr("Исходные записи выписки")
                        text: dialog.origins.map(source =>
                            qsTr("%1\n%2").arg(source.kind === "bank_entry_csv" ? "CSV" : "OFX")
                                .arg(typeof source.raw === "string" ? source.raw : JSON.stringify(source.raw, null, 2))
                        ).join("\n\n")
                    }
                }
            }

            BankAccountingForm {
                id: accounting
                entry: dialog.operation
                accounts: dialog.accounts
                bankEntries: dialog.bankEntries
                allocations: dialog.allocations
                transfer: dialog.transfer
                extensionPreview: dialog.extensionPreview
                busy: !!dialog.pending
                onActionRequested: (action, args) => dialog.request(action, args)
            }

            ColumnLayout {
                ComboBox {
                    id: cardChoice
                    Layout.fillWidth: true
                    model: dialog.cards.map(card => ({id:card.id,
                        label:qsTr("%1 %2 · %3").arg(card.display_name || "").arg(card.last_four || "")
                            .arg(card.status === "closed" ? qsTr("закрыта") : card.expires_in_month || "")}))
                    textRole: "label"
                    valueRole: "id"
                    currentIndex: dialog.cards.findIndex(card => card.id === dialog.cardId)
                    onActivated: dialog.cardId = currentValue
                    Accessible.name: qsTr("Выпуск карты")
                }
                Flow {
                    Layout.fillWidth: true
                    spacing: 6
                    Button {
                        text: qsTr("Указать карту")
                        enabled: !!dialog.cardId && !dialog.pending
                        onClicked: dialog.request("ledger_bank_card_assign", {card:dialog.cardId})
                    }
                    Button {
                        text: qsTr("Добавить")
                        enabled: !dialog.pending
                        onClicked: cardEditor.edit("ledger_bank_card_create")
                    }
                    Button {
                        text: qsTr("Изменить или продлить")
                        enabled: !!dialog.cardId && !dialog.pending
                        onClicked: cardEditor.edit("ledger_bank_card_edit")
                    }
                    Button {
                        text: qsTr("Перевыпустить")
                        enabled: !!dialog.cardId && !dialog.pending
                        onClicked: cardEditor.edit("ledger_bank_card_replace")
                    }
                    Button {
                        text: qsTr("Закрыть карту")
                        enabled: !!dialog.cardId && !dialog.pending &&
                            dialog.cards.some(card => card.id === dialog.cardId && card.status !== "closed")
                        onClicked: dialog.request("ledger_bank_card_close", {card:dialog.cardId})
                    }
                }
                Item { Layout.fillHeight: true }
            }
        }
        Repeater {
            model: dialog.periodIds
            Button {
                required property string modelData
                text: qsTr("Переоткрыть период %1").arg(modelData)
                enabled: !dialog.pending
                onClicked: dialog.request("ledger_bank_reopen", {period:modelData})
            }
        }
        Label { visible: text.length > 0; text: dialog.notice; wrapMode: Text.Wrap; Layout.fillWidth: true }
    }

    ModalDialog {
        id: cardEditor
        width: Math.min(450, dialog.hostWidth - 24)
        property string action: ""
        title: qsTr("Данные выпуска карты")
        standardButtons: Dialog.Save | Dialog.Cancel
        function edit(kind) {
            action = kind
            const current = kind === "ledger_bank_card_edit" ? dialog.cards.find(card => card.id === dialog.cardId) : null
            cardName.text = current ? current.display_name || "" : ""
            cardLastFour.text = current ? current.last_four || "" : ""
            cardExpiry.text = current ? current.expires_in_month || "" : ""
            open()
        }
        onAccepted: dialog.request(action, {
            card:dialog.cardId, display_name:cardName.text, last_four:cardLastFour.text, expires_in_month:cardExpiry.text
        })
        contentItem: ColumnLayout {
            TextField { id: cardName; placeholderText: qsTr("Название карты"); Layout.fillWidth: true }
            TextField { id: cardLastFour; placeholderText: qsTr("Последние четыре цифры"); Layout.fillWidth: true; maximumLength: 4 }
            TextField { id: cardExpiry; placeholderText: qsTr("Месяц окончания, ГГГГ-ММ"); Layout.fillWidth: true }
        }
    }
}
