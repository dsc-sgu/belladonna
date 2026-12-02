import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ScrollView {
    id: form
    required property var entry
    required property var accounts
    required property var bankEntries
    required property var allocations
    required property var transfer
    required property var extensionPreview
    required property bool busy
    property var previewInput: null
    signal actionRequested(string action, var args)
    readonly property bool credit: !!entry && entry.signed_amount_minor > 0
    readonly property string mode: modeChoice.currentValue || ""
    readonly property var targetAccounts: accounts.filter(row => !row.archived_at && row.accounting_start_date &&
        (row.account_type === "asset" || (mode === "allocate" && row.account_type === "liability") ||
            (credit && mode === "allocate" ? row.account_type === "income" : row.account_type === "expense")))

    function reset() {
        split.clear()
        date.text = Qt.formatDate(new Date(), "yyyy-MM-dd")
        startDate.clear()
        principal.text = ""
        feeAmount.text = ""
        previewInput = null
        modeChoice.currentIndex = 0
    }

    function parts() {
        const values = []
        for (let index = 0; index < split.count; ++index) {
            const row = split.get(index)
            values.push({account_id:row.account_id, amount_minor:row.amount_minor})
        }
        return values
    }

    function loadCurrentParts() {
        split.clear()
        if (!allocations.length)
            return
        const current = allocations[allocations.length - 1]
        for (const part of current.parts)
            split.append({account_id:part.account_id, amount_minor:String(part.amount_minor)})
    }

    function commit() {
        if (mode === "allocate") {
            actionRequested("ledger_bank_allocate", {
                confirmed_on:date.text,
                revision:allocations.length ? String(allocations[allocations.length - 1].revision) : "0",
                parts:parts()
            })
        } else if (mode === "refund") {
            actionRequested("ledger_bank_refund", {original:original.currentValue || "", parts:parts()})
        } else if (mode === "transfer") {
            const existing = transfer
            const fee = existing
                ? (existing.fee_account_id ? {account_id:existing.fee_account_id, amount_minor:String(existing.fee_minor)} : null)
                : (feeAmount.text.length ? {account_id:feeAccount.currentValue, amount_minor:feeAmount.text} : null)
            actionRequested("ledger_bank_transfer", {
                incoming:incoming.currentValue || "", principal_minor:existing ? String(existing.principal_minor) : principal.text,
                fee:fee
            })
        }
    }

    ListModel { id: split }

    ColumnLayout {
        width: form.availableWidth
        ComboBox {
            id: modeChoice
            Layout.fillWidth: true
            textRole: "title"
            valueRole: "id"
            model: form.credit
                ? [{id:"allocate", title:qsTr("Разнести зачисление")}, {id:"refund", title:qsTr("Подтвердить возврат")},
                   {id:"start", title:qsTr("Перенести начало учёта")}]
                : [{id:"allocate", title:qsTr("Разнести списание")}, {id:"transfer", title:qsTr("Собственный перевод")},
                   {id:"start", title:qsTr("Перенести начало учёта")}]
            onActivated: {
                split.clear()
                form.previewInput = null
            }
            Accessible.name: qsTr("Действие со строкой выписки")
        }

        ComboBox {
            id: original
            Layout.fillWidth: true
            visible: form.mode === "refund"
            textRole: "title"
            valueRole: "id"
            model: [{id:"", title:qsTr("Без исходной операции")}].concat(form.bankEntries
                .filter(row => row.signed_amount_minor < 0)
                .map(row => ({id:row.id,title:qsTr("%1 · %2").arg(row.accounting_date).arg(row.counterparty_name || row.external_key)})))
            Accessible.name: qsTr("Исходное списание")
        }

        TextField {
            id: date
            visible: form.mode === "allocate"
            placeholderText: qsTr("Дата подтверждения, ГГГГ-ММ-ДД")
            Layout.fillWidth: true
        }

        Button {
            text: qsTr("Загрузить действующую разбивку")
            visible: form.mode === "allocate" && form.allocations.length > 0
            onClicked: form.loadCurrentParts()
        }

        ColumnLayout {
            visible: form.mode === "allocate" || form.mode === "refund"
            Layout.fillWidth: true
            Repeater {
                model: split
                RowLayout {
                    id: partRow
                    required property int index
                    required property string account_id
                    required property string amount_minor
                    ComboBox {
                        Layout.fillWidth: true
                        model: form.targetAccounts
                        textRole: "name"
                        valueRole: "id"
                        currentIndex: form.targetAccounts.findIndex(account => account.id === partRow.account_id)
                        onActivated: split.setProperty(partRow.index, "account_id", currentValue)
                        Accessible.name: qsTr("Счёт назначения")
                    }
                    TextField {
                        text: partRow.amount_minor
                        placeholderText: qsTr("Копейки")
                        inputMethodHints: Qt.ImhDigitsOnly
                        onTextEdited: split.setProperty(partRow.index, "amount_minor", text)
                    }
                    Button {
                        text: qsTr("Убрать")
                        onClicked: split.remove(partRow.index)
                    }
                }
            }
            Button {
                text: qsTr("Добавить часть")
                enabled: form.targetAccounts.length > 0
                onClicked: split.append({account_id:form.targetAccounts[0].id, amount_minor:""})
            }
        }

        ColumnLayout {
            visible: form.mode === "transfer"
            Layout.fillWidth: true
            ComboBox {
                id: incoming
                Layout.fillWidth: true
                model: [{id:"", title:qsTr("Зачисление пока отсутствует")}].concat(form.bankEntries
                    .filter(row => row.signed_amount_minor > 0 && form.entry && row.bank_account_id !== form.entry.bank_account_id)
                    .map(row => ({id:row.id,title:qsTr("%1 · %2").arg(row.accounting_date).arg(row.counterparty_name || row.external_key)})))
                textRole: "title"
                valueRole: "id"
                Accessible.name: qsTr("Входящая строка перевода")
            }
            TextField {
                id: principal
                visible: !form.transfer
                placeholderText: qsTr("Сумма перевода в копейках")
                inputMethodHints: Qt.ImhDigitsOnly
                Layout.fillWidth: true
            }
            RowLayout {
                visible: !form.transfer
                TextField {
                    id: feeAmount
                    placeholderText: qsTr("Комиссия в копейках")
                    inputMethodHints: Qt.ImhDigitsOnly
                    Layout.fillWidth: true
                }
                ComboBox {
                    id: feeAccount
                    visible: !!feeAmount.text
                    Layout.fillWidth: true
                    model: form.accounts.filter(row => row.account_type === "expense" && !row.archived_at)
                    textRole: "name"
                    valueRole: "id"
                    Accessible.name: qsTr("Счёт расхода для комиссии")
                }
            }
            Label {
                visible: !!form.transfer
                text: form.transfer && form.transfer.incoming_entry_id ? qsTr("Обе стороны проведены") : qsTr("Исходящая сторона проведена")
            }
        }

        ColumnLayout {
            visible: form.mode === "start"
            Layout.fillWidth: true
            ComboBox {
                id: historyAccount
                Layout.fillWidth: true
                model: form.accounts.filter(row => row.accounting_start_date && !row.archived_at &&
                    (row.account_type === "asset" || row.account_type === "liability"))
                textRole: "name"
                valueRole: "id"
                onActivated: form.previewInput = null
                Accessible.name: qsTr("Денежный счёт")
            }
            TextField {
                id: startDate
                Layout.fillWidth: true
                placeholderText: qsTr("Новая дата начала, ГГГГ-ММ-ДД")
                onTextEdited: form.previewInput = null
            }
            RowLayout {
                Button {
                    text: qsTr("Предпросмотр")
                    enabled: !!historyAccount.currentValue && !!startDate.text && !form.busy
                    onClicked: {
                        const account = historyAccount.model[historyAccount.currentIndex]
                        form.previewInput = {account:account.id, expected_starts_on:account.accounting_start_date, starts_on:startDate.text}
                        form.actionRequested("ledger_bank_start_preview", form.previewInput)
                    }
                }
                Button {
                    text: qsTr("Подтвердить перенос")
                    enabled: !!form.extensionPreview && !!form.previewInput && !form.busy
                    onClicked: form.actionRequested("ledger_bank_start_confirm", Object.assign({}, form.previewInput, {
                        command_id:form.extensionPreview.command_id
                    }))
                }
            }
            Label {
                visible: !!form.extensionPreview && !!form.previewInput
                text: form.extensionPreview ? qsTr("Остаток на новой границе %1 коп., на прежней %2 коп.")
                    .arg(form.extensionPreview.preview.new_opening_minor).arg(form.extensionPreview.preview.previous_opening_minor) : ""
            }
        }

        Button {
            visible: form.mode !== "start" && form.mode !== ""
            text: qsTr("Подтвердить")
            enabled: !form.busy && (form.mode === "transfer"
                ? (!!principal.text || (!!form.transfer && !form.transfer.incoming_entry_id && !!incoming.currentValue))
                : split.count > 0)
            onClicked: form.commit()
        }
    }
}
