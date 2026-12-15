import QtQuick
import QtTest
import "../../qml" as Belladona

Item {
    width: 900
    height: 600

    QtObject {
        id: application
        property var selected: ["initial"]
        property var snapshot: ({
            providers: [{key:"fns", name:"Мои чеки онлайн"}, {key:"anytype", name:"Anytype"},
                {key:"ofx", name:"Банковская выписка OFX"}, {key:"json", name:"JSON"}],
            connections: [
                {connection_id: "initial", name: "Первое", provider_key: "fns", selected: true},
                {connection_id: "second", name: "Второе", provider_key: "anytype", selected: false}
            ],
            schedule: {enabled:true, cron:"0 18 * * 0"},
            run: {local:false}
        })
        property bool busy: false
        property string notice: ""
        property string savedRule: ""
        property var savedConnection: null
        property int launches: 0
        property int stops: 0
        signal reply(string request, var data, string error)

        function select_connections(ids) {
            selected = ids
            snapshot = Object.assign({}, snapshot, {
                connections: snapshot.connections.map(row => Object.assign({}, row, {selected: ids.includes(row.connection_id)}))
            })
        }
        function start_sync() {
            ++launches
            snapshot = Object.assign({}, snapshot, {run: {local:true}})
            busy = true
        }
        function cancel_sync() {
            ++stops
            busy = false
        }
        function command(request, command, argument) {
            Qt.callLater(() => {
                if (command === "preview")
                    reply(request, {description:"cron", timezone:"UTC", next:["2026-12-06"]}, argument.cron === "wrong" ? "Ошибка cron" : "")
                else if (command === "save_schedule") {
                    savedRule = argument.cron
                    reply(request, {}, "")
                } else if (command === "spaces") {
                    reply(request, [{id:"space", name:"Тестовый спейс"}], "")
                } else if (command === "types") {
                    reply(request, [{key:"expense", name:"Расход"}], "")
                } else if (command === "fields") {
                    reply(request, [{key:"amount", name:"Сумма", format:"number"}], "")
                } else if (command === "save_connection") {
                    savedConnection = argument
                    reply(request, {connection_id:"anytype"}, "")
                } else if (command === "anytype_delivery_details") {
                    reply(request, {
                        operation_key:"fixture", state:"unknown", request:{external_id:null, archive:false},
                        diagnostic:{status:503, reason:"Сбой сервера"}
                    }, "")
                } else if (command === "anytype_authorize_retry") {
                    reply(request, null, argument.operation_key === "fixture" ? "" : "Неизвестная операция")
                }
            })
        }
    }

    ListModel {
        id: connections
        ListElement { connection_id: "initial"; name: "Первое"; provider_key: "fns"; selected: true }
        ListElement { connection_id: "second"; name: "Второе"; provider_key: "anytype"; selected: false }
    }

    Belladona.SyncPage { id: page; desktop: application; connectionsModel: connections; anchors.fill: parent }
    Belladona.ScheduleDialog { id: schedule; desktop: application }
    Belladona.ConnectionDialog { id: wizard; desktop: application }

    TestCase {
        name: "Рабочие сценарии"
        when: windowShown

        function test_providerOptionsComeFromSnapshot() {
            const previous = application.snapshot
            application.snapshot = Object.assign({}, previous, {
                providers: previous.providers.filter(row => row.key !== "anytype")
            })
            wizard.openFor(null)
            const picker = findChild(wizard, "connectionProvider")
            const options = picker.model.map(row => row.key)
            wizard.close()
            application.snapshot = previous
            compare(options.join(","), "fns,ofx,json")
        }

        function test_anytypePartialMapping() {
            wizard.openFor(null)
            const picker = findChild(wizard, "connectionProvider")
            verify(picker.model.some(row => row.key === "anytype"))
            wizard.provider = "anytype"
            wizard.next()
            compare(wizard.step, 1)
            wizard.next()
            tryCompare(wizard, "step", 2)
            wizard.next()
            tryCompare(wizard, "step", 3)
            wizard.chooseType("expense", "expense")
            wizard.next()
            tryCompare(wizard, "pending", "")
            compare(wizard.step, 4)
            compare(wizard.availableFields.expense.length, 1)
            wizard.chooseField("expense", "amount_cents", "amount", "both", "rubles")
            wizard.next()
            tryCompare(wizard, "visible", false)
            compare(application.savedConnection.mappings.length, 1)
            compare(application.savedConnection.mappings[0].fields[0].conversion, "rubles")
        }

        function test_wizardOffersLedgerMappingsAndOfx() {
            verify(!!wizard.labels.ledger_account)
            verify(wizard.localFields.posting.includes("transaction_id"))
            verify(wizard.localFields.posting.includes("account_id"))
            wizard.openFor(null)
            wizard.provider = "ofx"
            wizard.next()
            const input = findChild(wizard, "connectionFile")
            verify(input.visible)
            input.text = "/tmp/fixture.ofx"
            findChild(wizard, "connectionCsv").text = "/tmp/fixture.csv"
            wizard.next()
            tryCompare(wizard, "visible", false)
            compare(application.savedConnection.provider, "ofx")
            compare(application.savedConnection.output, "/tmp/fixture.ofx")
            compare(application.savedConnection.csv, "/tmp/fixture.csv")
        }

        function test_fnsCanSaveAnOptionalToken() {
            wizard.openFor(null)
            wizard.next()
            const tokenField = findChild(wizard, "connectionToken")
            verify(tokenField.visible)
            compare(tokenField.echoMode, TextInput.Password)
            tokenField.text = "fixture-fns-token"
            wizard.next()
            tryCompare(wizard, "visible", false)
            compare(application.savedConnection.provider, "fns")
            compare(application.savedConnection.token, "fixture-fns-token")
            compare(tokenField.text, "")
        }

        function test_fnsDiagnosticCanBeReadDuringSync_data() {
            return [
                {tag: "детализация", endpoint: "/api/v1/receipt/fiscal_data", request: {key: "fixture"},
                    status: 200, response: "<invalid>", reason: "JSON"},
                {tag: "список", endpoint: "/api/v1/receipt", request: {offset: 0},
                    status: 422, response: "invalid receipt filter", reason: "ФНС отклонила запрос"}
            ]
        }

        function test_fnsDiagnosticCanBeReadDuringSync(data) {
            const previous = application.snapshot
            application.busy = true
            application.snapshot = Object.assign({}, previous, {run: {connections: [{
                connection_id: "initial",
                error: {message: data.reason, details: {fns_details: [Object.assign({method: "POST"}, data)]}}
            }]}})
            const button = findChild(page, "fnsDetails")
            tryCompare(button, "visible", true)
            mouseClick(button)
            const diagnostics = findChild(page, "fnsDiagnostics")
            tryCompare(diagnostics, "visible", true)
            compare(diagnostics.modality, Qt.NonModal)
            const text = findChild(diagnostics, "fnsDiagnosticText")
            verify(text.text.includes("POST " + data.endpoint))
            verify(text.text.includes("HTTP " + data.status))
            verify(text.text.includes(data.response))
            diagnostics.close()
            application.busy = false
            application.snapshot = previous
        }

        function test_anytypeDetailsPreserveStatusAlignment() {
            const previous = application.snapshot
            application.snapshot = Object.assign({}, previous, {run: {connections: [
                {connection_id:"initial", read_status:"succeeded"},
                {connection_id:"second", error:{code:"delivery_unknown", message:"Исход отправки требует сверки"}}
            ]}})
            const first = findChild(page, "syncStatus-initial")
            const second = findChild(page, "syncStatus-second")
            verify(first)
            verify(second)
            tryVerify(() => first.mapToItem(page, 0, 0).x === second.mapToItem(page, 0, 0).x)
            mouseClick(findChild(page, "anytypeDetails"))
            const diagnostics = findChild(page, "anytypeDiagnostics")
            tryCompare(diagnostics, "visible", true)
            tryVerify(() => diagnostics.operation?.diagnostic?.status === 503)
            const retry = findChild(diagnostics, "anytypeRetry")
            verify(retry.visible)
            mouseClick(retry)
            const confirmation = findChild(diagnostics, "confirmAnytypeRetry")
            tryCompare(confirmation, "visible", true)
            confirmation.accept()
            tryCompare(diagnostics, "retryApproved", true)
            compare(retry.visible, false)
            diagnostics.close()
            application.snapshot = previous
        }

        function test_selectionAndRun() {
            const all = findChild(page, "selectAllConnections")
            const run = findChild(page, "runSynchronization")
            compare(all.checkState, Qt.PartiallyChecked)
            mouseClick(all)
            compare(application.selected.length, 2)
            mouseClick(all)
            compare(application.selected.length, 0)
            compare(run.enabled, false)
            mouseClick(all)
            mouseClick(run)
            compare(application.launches, 1)
            compare(run.text, "Остановить")
            mouseClick(run)
            compare(application.stops, 1)
        }

        function test_visualAndManualSchedule() {
            schedule.openRule("0 18 * * 0")
            tryCompare(schedule, "visible", true)
            compare(schedule.manual, false)
            const manual = findChild(schedule, "editManualCron")
            mouseClick(manual)
            compare(schedule.manual, true)
            const field = findChild(schedule, "cronExpression")
            const save = findChild(schedule, "saveSchedule")
            compare(field.text, "0 18 * * 0")
            field.text = "wrong"
            field.textEdited()
            tryCompare(save, "enabled", false)
            field.text = "0,30 18-21 * * 0"
            field.textEdited()
            tryCompare(save, "enabled", true)
            mouseClick(save)
            tryCompare(schedule, "visible", false)
            compare(application.savedRule, "0,30 18-21 * * 0")
            schedule.openRule(application.savedRule)
            compare(schedule.manual, true)
            compare(field.text, application.savedRule)
            schedule.close()
        }
    }
}
