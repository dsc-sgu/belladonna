import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts

ModalDialog {
    id: wizard
    required property var desktop
    property int step: 0
    property int serial: 0
    property string pending: ""
    property string draftId: ""
    property string revision: ""
    property string provider: "fns"
    property string spaceId: ""
    property var availableSpaces: []
    property var availableTypes: []
    property var availableFields: ({})
    property var mappings: []
    property string validationError: ""
    property bool reading: true
    property bool writing: true
    readonly property var labels: ({
        receipt: qsTr("Чек"), expense: qsTr("Трата"), store: qsTr("Магазин"),
        counterparty: qsTr("Контрагент"), expense_category: qsTr("Категория трат"),
        ledger_account: qsTr("Счёт книги"), ledger_transaction: qsTr("Транзакция книги"),
        posting: qsTr("Проводка")
    })
    readonly property var localFields: ({
        receipt: ["reported_total_cents", "item_total_cents", "occurred_at", "fiscal_operation", "fiscal_drive_number", "fiscal_document_number", "fiscal_sign", "store_id"],
        expense: ["title", "amount_cents", "expense_date", "note", "receipt_id", "store_id", "category_id", "counterparty_id", "billing_from", "billing_to"],
        store: ["name", "address"], counterparty: ["name"], expense_category: ["name"],
        ledger_account: ["name", "account_type", "currency_code", "accounting_start_date", "archived_at"],
        ledger_transaction: ["description", "accounting_date", "currency_code"],
        posting: ["transaction_id", "account_id", "side", "amount_minor", "currency_code"]
    })
    readonly property var fieldLabels: ({
        reported_total_cents: qsTr("Итог ФНС"), item_total_cents: qsTr("Сумма позиций"),
        occurred_at: qsTr("Дата расчёта"), fiscal_operation: qsTr("Вид операции"),
        fiscal_drive_number: qsTr("Фискальный накопитель"), fiscal_document_number: qsTr("Фискальный документ"),
        fiscal_sign: qsTr("Фискальный признак"), title: qsTr("Назначение"), amount_cents: qsTr("Сумма"),
        expense_date: qsTr("Дата"), note: qsTr("Заметка"), receipt_id: qsTr("Чек"),
        store_id: qsTr("Магазин"), category_id: qsTr("Категория"), counterparty_id: qsTr("Контрагент"),
        billing_from: qsTr("Начало расчётного периода"), billing_to: qsTr("Конец расчётного периода"),
        name: qsTr("Название"), address: qsTr("Адрес"),
        account_type: qsTr("Вид счёта"), currency_code: qsTr("Валюта"),
        accounting_start_date: qsTr("Начало учёта"), archived_at: qsTr("Дата архивации"),
        description: qsTr("Описание"), accounting_date: qsTr("Учётная дата"),
        transaction_id: qsTr("Транзакция"), account_id: qsTr("Счёт"),
        side: qsTr("Дебет или кредит"), amount_minor: qsTr("Сумма проводки")
    })
    width: Math.min(720, parent.width - 30)
    height: Math.min(610, parent.height - 30)
    title: draftId ? qsTr("Настроить подключение") : qsTr("Добавить агрегатор")

    function openFor(connection) {
        draftId = connection ? connection.connection_id : ""
        revision = ""
        provider = connection ? connection.provider_key : "fns"
        step = connection ? 1 : 0
        nameField.text = connection ? connection.name : ""
        phone.text = ""
        api.text = "http://127.0.0.1:31009"
        token.text = ""
        path.text = ""
        csvPath.text = ""
        spaceId = ""
        mappings = []
        availableSpaces = []
        availableTypes = []
        availableFields = ({})
        reading = true
        writing = true
        validationError = ""
        pending = ""
        open()
        if (connection)
            request("settings", {})
    }

    function request(action, parameters) {
        pending = "wizard-" + (++serial) + "-" + action
        validationError = ""
        desktop.command(pending, action, Object.assign({
            id: draftId || null, base_url: api.text,
            token: provider === "anytype" || (provider === "fns" && action === "save_connection") ? token.text : "",
            space_id: spaceId
        }, parameters))
    }

    function next() {
        if (step === 0) {
            if (!nameField.text)
                nameField.text = ({fns:qsTr("Мои чеки онлайн"), json:"JSON",
                    anytype:"Anytype", ofx:qsTr("Банковская выписка")})[provider]
            step = 1
        } else if (step === 1 && provider === "anytype") {
            request("spaces", {})
        } else if (step === 2) {
            request("types", {})
        } else if (step === 3) {
            step = 4
            loadFields()
        } else {
            request("save_connection", {
                provider: provider, name: nameField.text, phone: phone.text || null,
                output: path.text, csv: csvPath.text,
                expected_revision: draftId ? revision : null, read: reading, write: writing, mappings: mappings
            })
        }
    }

    function loadFields() {
        const rule = mappings.find(item => !Object.prototype.hasOwnProperty.call(availableFields, item.external_type))
        if (rule)
            request("fields", {type: rule.external_type})
    }

    function setSpace(space) {
        if (space !== spaceId) {
            spaceId = space
            mappings = []
            availableFields = ({})
        }
    }

    function chooseType(kind, value) {
        const next = mappings.filter(rule => rule.local_type !== kind)
        if (value)
            next.push({local_type: kind, external_type: value, fields: []})
        mappings = next
    }

    function chooseField(kind, local, field, direction, conversion) {
        mappings = mappings.map(rule => {
            if (rule.local_type !== kind)
                return rule
            const fields = rule.fields.filter(item => item.local_field !== local)
            if (field)
                fields.push({local_field: local, external_field: field, direction: direction, conversion: conversion})
            return {local_type: kind, external_type: rule.external_type, fields: fields}
        })
    }

    onClosed: {
        token.clear()
        pending = ""
    }

    Connections {
        target: wizard.desktop
        function onReply(request, data, error) {
            if (request !== wizard.pending || !wizard.visible)
                return
            wizard.pending = ""
            wizard.validationError = error
            if (error)
                return
            if (request.endsWith("-settings")) {
                wizard.revision = data.config_revision
                wizard.reading = data.read
                wizard.writing = data.write
                phone.text = data.settings.phone || ""
                path.text = data.settings.output || data.settings.ofx_path || ""
                csvPath.text = data.settings.ofx_csv_path || ""
                api.text = data.settings.base_url || api.text
                wizard.spaceId = data.settings.space_id || ""
                wizard.mappings = data.settings.mappings || []
            } else if (request.endsWith("-spaces")) {
                wizard.availableSpaces = data
                if (!wizard.spaceId && data.length)
                    wizard.setSpace(data[0].id)
                wizard.step = 2
            } else if (request.endsWith("-types")) {
                wizard.availableTypes = data
                wizard.availableFields = ({})
                wizard.step = 3
            } else if (request.endsWith("-fields")) {
                const rule = wizard.mappings.find(item => !Object.prototype.hasOwnProperty.call(wizard.availableFields, item.external_type))
                if (rule)
                    wizard.availableFields = Object.assign({}, wizard.availableFields, {[rule.external_type]: data})
                wizard.loadFields()
            } else if (request.endsWith("-save_connection")) {
                wizard.close()
            }
        }
    }

    function localPath(file) {
        const decoded = decodeURIComponent(file.toString().replace(/^file:\/\//, ""))
        return Qt.platform.os === "windows" ? decoded.replace(/^\/(\w:)/, "$1") : decoded
    }

    FileDialog {
        id: chooseFile
        fileMode: wizard.provider === "ofx" ? FileDialog.OpenFile : FileDialog.SaveFile
        nameFilters: wizard.provider === "ofx" ? [qsTr("Выписки OFX (*.ofx *.OFX)")] : [qsTr("Файлы JSON (*.json)")]
        defaultSuffix: wizard.provider === "ofx" ? "" : "json"
        onAccepted: path.text = wizard.localPath(selectedFile)
    }

    FileDialog {
        id: chooseCsv
        fileMode: FileDialog.OpenFile
        nameFilters: [qsTr("Файлы CSV (*.csv *.CSV)")]
        onAccepted: csvPath.text = wizard.localPath(selectedFile)
    }

    contentItem: ColumnLayout {
        ScrollView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: availableWidth
            ColumnLayout {
                width: parent.width
                ComboBox {
                    visible: wizard.step === 0
                    textRole: "name"
                    valueRole: "key"
                    model: [{key:"fns",name:qsTr("Мои чеки онлайн")}, {key:"anytype",name:"Anytype"},
                        {key:"json",name:"JSON"}, {key:"ofx",name:qsTr("Банковская выписка OFX")}]
                    currentIndex: model.findIndex(row => row.key === wizard.provider)
                    onActivated: {
                        token.clear()
                        wizard.provider = currentValue
                    }
                }
                Label { visible: wizard.step === 1; text: qsTr("Название") }
                TextField { id: nameField; visible: wizard.step === 1; Layout.fillWidth: true }
                TextField {
                    id: phone
                    visible: wizard.step === 1 && wizard.provider === "fns"
                    placeholderText: qsTr("Номер телефона")
                    Layout.fillWidth: true
                }
                RowLayout {
                    visible: wizard.step === 1 && (wizard.provider === "json" || wizard.provider === "ofx")
                    TextField {
                        id: path
                        objectName: "connectionFile"
                        placeholderText: wizard.provider === "ofx" ? qsTr("Файл выписки") : qsTr("Файл выгрузки")
                        Layout.fillWidth: true
                    }
                    Button { text: qsTr("Выбрать…"); onClicked: chooseFile.open() }
                }
                RowLayout {
                    visible: wizard.step === 1 && wizard.provider === "ofx"
                    TextField {
                        id: csvPath
                        objectName: "connectionCsv"
                        placeholderText: qsTr("Дополнение CSV (необязательно)")
                        Layout.fillWidth: true
                    }
                    Button { text: qsTr("Выбрать…"); onClicked: chooseCsv.open() }
                }
                TextField {
                    id: api
                    visible: wizard.step === 1 && wizard.provider === "anytype"
                    placeholderText: qsTr("Адрес API")
                    Layout.fillWidth: true
                }
                TextField {
                    id: token
                    objectName: "connectionToken"
                    visible: api.visible || (wizard.step === 1 && wizard.provider === "fns")
                    placeholderText: wizard.provider === "fns" ? qsTr("Токен доступа ФНС (необязательно)") :
                        wizard.draftId ? qsTr("Пустое поле оставляет сохранённый токен") : qsTr("Токен API")
                    echoMode: TextInput.Password
                    inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText
                    Layout.fillWidth: true
                }
                RowLayout {
                    visible: api.visible
                    CheckBox { text: qsTr("Читать"); checked: wizard.reading; onClicked: wizard.reading = checked }
                    CheckBox { text: qsTr("Записывать"); checked: wizard.writing; onClicked: wizard.writing = checked }
                }
                ComboBox {
                    visible: wizard.step === 2
                    model: wizard.availableSpaces
                    textRole: "name"
                    valueRole: "id"
                    currentIndex: model.findIndex(row => row.id === wizard.spaceId)
                    onActivated: wizard.setSpace(currentValue)
                }
                Repeater {
                    model: wizard.step === 3 ? Object.keys(wizard.labels) : []
                    RowLayout {
                        id: typeRow
                        required property string modelData
                        readonly property var saved: wizard.mappings.find(row => row.local_type === modelData)
                        Label { text: wizard.labels[typeRow.modelData]; Layout.fillWidth: true }
                        ComboBox {
                            textRole: "name"
                            valueRole: "key"
                            model: {
                                const choices = [{key:"",name:qsTr("Без сопоставления")}].concat(wizard.availableTypes)
                                if (typeRow.saved && !choices.some(row => row.key === typeRow.saved.external_type))
                                    choices.push({key:typeRow.saved.external_type,name:qsTr("Тип недоступен · %1").arg(typeRow.saved.external_type)})
                                return choices
                            }
                            currentIndex: typeRow.saved ? model.findIndex(row => row.key === typeRow.saved.external_type) : 0
                            onActivated: wizard.chooseType(typeRow.modelData, currentValue)
                        }
                    }
                }
                Repeater {
                    model: wizard.step === 4 ? wizard.mappings : []
                    ColumnLayout {
                        id: typeFields
                        required property var modelData
                        Label { text: wizard.labels[typeFields.modelData.local_type]; font.bold: true }
                        Repeater {
                            model: wizard.localFields[typeFields.modelData.local_type] || []
                            RowLayout {
                                id: fieldRow
                                required property string modelData
                                readonly property var existing: typeFields.modelData.fields.find(field => field.local_field === modelData)
                                readonly property bool readOnlyLocally: kind === "receipt" || modelData === "receipt_id" ||
                                    kind === "ledger_account" || kind === "posting" ||
                                    (kind === "ledger_transaction" && modelData !== "description")
                                readonly property string kind: typeFields.modelData.local_type
                                function save(value, direction, conversion) {
                                    wizard.chooseField(kind, modelData, value, direction, conversion)
                                }
                                Label { text: wizard.fieldLabels[fieldRow.modelData]; Layout.fillWidth: true }
                                ComboBox {
                                    id: external
                                    textRole: "name"
                                    valueRole: "key"
                                    model: {
                                        const fields = wizard.availableFields[typeFields.modelData.external_type] || []
                                        const result = [{key:"",name:qsTr("Без сопоставления")}]
                                        const reference = fieldRow.kind === "posting" &&
                                            (fieldRow.modelData === "account_id" || fieldRow.modelData === "transaction_id")
                                        for (const field of fields) {
                                            if (!reference || field.format === "objects")
                                                result.push({key:field.key, name:field.name + " · " + field.format})
                                        }
                                        if (fieldRow.existing && !result.some(row => row.key === fieldRow.existing.external_field))
                                            result.push({key:fieldRow.existing.external_field,name:qsTr("Поле недоступно · %1").arg(fieldRow.existing.external_field)})
                                        return result
                                    }
                                    currentIndex: fieldRow.existing ? model.findIndex(row => row.key === fieldRow.existing.external_field) : 0
                                    onActivated: fieldRow.save(currentValue, direction.currentValue || "export", conversion.checked ? "rubles" : null)
                                }
                                ComboBox {
                                    id: direction
                                    enabled: !!external.currentValue
                                    textRole: "name"
                                    valueRole: "key"
                                    model: {
                                        const modes = []
                                        if (wizard.writing)
                                            modes.push({key:"export",name:qsTr("Экспорт")})
                                        if (wizard.reading && !fieldRow.readOnlyLocally)
                                            modes.push({key:"import",name:qsTr("Импорт")})
                                        if (wizard.reading && wizard.writing && !fieldRow.readOnlyLocally)
                                            modes.push({key:"both",name:qsTr("В обе стороны")})
                                        return modes
                                    }
                                    currentIndex: fieldRow.existing ? model.findIndex(row => row.key === fieldRow.existing.direction) : 0
                                    onActivated: fieldRow.save(external.currentValue, currentValue, conversion.checked ? "rubles" : null)
                                }
                                CheckBox {
                                    id: conversion
                                    visible: /_(cents|minor)$/.test(fieldRow.modelData)
                                    enabled: !!external.currentValue
                                    text: qsTr("₽")
                                    checked: !!fieldRow.existing && fieldRow.existing.conversion === "rubles"
                                    onClicked: fieldRow.save(external.currentValue, direction.currentValue, checked ? "rubles" : null)
                                }
                            }
                        }
                    }
                }
            }
        }
        Label { visible: wizard.validationError !== ""; text: wizard.validationError; Layout.fillWidth: true; wrapMode: Text.Wrap }
        RowLayout {
            Button {
                visible: wizard.step >= 2
                text: qsTr("Обновить")
                enabled: !wizard.pending
                onClicked: {
                    if (wizard.step === 4) {
                        wizard.availableFields = ({})
                        wizard.loadFields()
                    } else
                        wizard.request(wizard.step === 2 ? "spaces" : "types", {})
                }
            }
            Item { Layout.fillWidth: true }
            Button { text: qsTr("Отмена"); onClicked: wizard.close() }
            Button {
                text: qsTr("Назад")
                enabled: wizard.step > (wizard.draftId ? 1 : 0) && !wizard.pending
                onClicked: --wizard.step
            }
            Button {
                text: wizard.step === 4 || (wizard.provider !== "anytype" && wizard.step === 1) ?
                    qsTr("Сохранить") : qsTr("Далее")
                enabled: !wizard.pending && (!wizard.draftId || wizard.revision !== "")
                         && (wizard.step !== 2 || wizard.spaceId !== "")
                onClicked: wizard.next()
            }
        }
    }
}
