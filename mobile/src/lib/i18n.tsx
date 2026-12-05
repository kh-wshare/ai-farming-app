// App text in every supported language (NFR-14: local languages).
//
// English is the source: add a key there first, and TypeScript then requires it in every other
// language. Placeholders look like {name}. Text that comes from the server (field names, advice
// titles) is translated by the server, not here.
//
// Which languages ship at launch is an open question (requirements §9). The Khmer strings are a
// first draft and must be checked by a native speaker before the pilot.
import {
  createContext,
  type JSX,
  type ReactNode,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";

import { storage } from "./storage";

const en = {
  "lang.label": "Language",

  "signIn.tagline": "Timely advice for every field, from your own farm data.",
  "signIn.expired": "You were signed out after a long time away. Please sign in again.",
  "signIn.phone": "Phone number",
  "signIn.phonePlaceholder": "Phone number",
  "signIn.phoneInvalid": "Enter your phone number, without the country code.",
  "signIn.code": "Code from SMS",
  "signIn.codeSentTo": "We sent a 6-digit code to {phone}.",
  "signIn.codeWrong": "That code is not right. Check the SMS and try again.",
  "signIn.resendIn": "Resend in {time}",
  "signIn.resend": "Send a new code",
  "signIn.changeNumber": "Change number",
  "signIn.sendCode": "Send code",
  "signIn.continue": "Continue",
  "signIn.privacy": "Your farm data belongs to you. You can export or delete it at any time.",
  "signIn.smsOnly": "No smartphone? Advice can also come by SMS.",
  "signIn.demo": "Demo mode: no SMS is sent. Use code {code}.",

  "error.network": "Can't reach the server. Check your connection and try again.",
  "error.generic": "Something went wrong. Please try again.",

  "home.morning": "Good morning",
  "home.afternoon": "Good afternoon",
  "home.evening": "Good evening",
  "home.alerts": "Alerts",
  "home.account": "Account",
  "home.attention": "Needs your attention",
  "home.newCount": "{count} new",
  "home.allDone": "Nothing needs you right now. We'll let you know when something does.",
  "home.confidentAgo": "{percent}% confident · {ago}",
  "home.aboutMinutes": "About {minutes} min",
  "home.startWatering": "Start watering",
  "home.later": "Later",
  "home.details": "See why",
  "home.yourFields": "Your fields",
  "home.seeAll": "See all",
  "home.moisture": "Soil moisture {percent}%",
  "home.noReading": "No reading yet",
  "home.offlineTitle": "You are offline.",
  "home.offlineBody": "Showing sample data until the server can be reached.",
  "home.sampleTitle": "Sample advice",
  "home.sampleBody": "Connect to the server to act on real advice.",
  "home.startedTitle": "Watering started",
  "home.snoozedTitle": "We'll remind you later",
  "home.sendFailed": "Couldn't send. Please try again.",
  "home.signOutTitle": "Sign out of this phone?",
  "home.signOut": "Sign out",
  "home.cancel": "Cancel",

  "advice.irrigation": "Irrigation",
  "advice.pest": "Pests",
  "advice.fertilizer": "Fertilizer",

  "weather.clear": "Sunny",
  "weather.partly_cloudy": "Partly cloudy",
  "weather.cloudy": "Cloudy",
  "weather.rain": "Rain",
  "weather.storm": "Storm",
  "weather.noRainDays": "No rain expected for {days} days",
  "weather.noRainDay": "No rain expected for a day",
  "weather.noRain": "No rain expected",
  "weather.rainNow": "Raining now",
  "weather.rainIn": "Rain expected in {hours} h",
  "weather.humidity": "Humidity {percent}%",
  "weather.wind": "Wind {speed} km/h",

  "time.justNow": "just now",
  "time.minutesAgo": "{n} min ago",
  "time.hoursAgo": "{n} h ago",
  "time.daysAgo": "{n} d ago",

  "tabs.home": "Home",
  "tabs.fields": "Fields",
  "tabs.scan": "Scan",
  "tabs.alerts": "Alerts",
  "tabs.ask": "Ask",
  "common.back": "Back",
  "common.cancel": "Cancel",

  "home.offlineSaved": "Showing saved data from {time}. Your actions will sync when you reconnect.",
  "home.queuedTitle": "Saved on this phone",
  "home.queuedBody": "It will be sent when you are back online.",

  "advice.title.irrigation": "Irrigation advice",
  "advice.title.weather": "Severe weather",
  "advice.title.outbreak": "Pest warning",
  "advice.title.pest": "Pest advice",
  "advice.title.fertilizer": "Fertilizer advice",
  "advice.waterNow": "Water now: {litres} L",
  "advice.minutes": "About {minutes} minutes of watering.",
  "advice.confidence": "Confidence",
  "advice.level.high": "High",
  "advice.level.medium": "Medium",
  "advice.level.low": "Low",
  "advice.confidenceValue": "{percent}% · {level}",
  "advice.why": "Why we suggest this",
  "advice.chartStart": "24 h ago",
  "advice.chartNow": "Now {percent}%",
  "advice.chartTarget": "Target {percent}%",
  "advice.chartLabel":
    "Soil moisture over the last 24 hours: from {from}% to {to}%. Target {target}%.",
  "advice.checksPassed": "Safety checks passed",
  "advice.action.irrigate": "Water now",
  "advice.action.auto": "Watering automatically",
  "advice.action.wait": "No watering needed",
  "advice.action.agronomist": "From your agronomist",
  "advice.action.weather": "Severe weather",
  "advice.action.outbreak": "Pest nearby",
  "advice.autoWatering": "Watering automatically: {litres} L",
  "advice.noWater": "No watering needed",
  "advice.reason.moisture": "Soil moisture is {percent}%.",
  "advice.reason.target": "The target is {low}–{high}%.",
  "advice.reason.rain": "{mm} mm of rain expected in the next 12 hours.",
  "advice.reason.noRain": "No rain expected in the next 12 hours.",
  "advice.reason.watered": "{litres} L already given today.",
  "advice.check.daily_water_cap": "Under the daily water limit",
  "advice.check.rain_forecast": "No heavy rain coming",
  "advice.check.stale_data": "Sensor data is recent",
  "advice.check.automation_off": "Automatic watering is on",
  "advice.check.low_confidence": "Confident enough to water automatically",
  "advice.notAuto.daily_water_cap":
    "Not watered automatically: it would pass the daily water limit.",
  "advice.notAuto.rain_forecast": "Not watered automatically: heavy rain is coming.",
  "advice.notAuto.stale_data": "Not watered automatically: no recent sensor reading.",
  "advice.notAuto.automation_off":
    "Not watered automatically: automatic watering is off for this field.",
  "advice.notAuto.low_confidence": "Not watered automatically: the advice is not confident enough.",
  "advice.autoTitle": "Water automatically next time",
  "advice.autoBody": "Only when confidence is {percent}% or higher",
  "advice.autoOn": "Automatic watering is on",
  "advice.autoOff": "Automatic watering is off",
  "advice.autoFailed": "Couldn't change automatic watering. Please try again.",
  "advice.wrong": "This advice looks wrong",
  "advice.wrongShort": "Looks wrong",
  "advice.wrongTitle": "What looks wrong?",
  "advice.wrongBody": "Your agronomist will see this, and the advice will be dismissed.",
  "advice.wrongPlaceholder": "For example: the field was watered yesterday",
  "advice.wrongSend": "Send",
  "advice.wrongSent": "Thanks. We'll use this to improve the advice.",
  "advice.notFound": "This advice is no longer available.",

  "field.status.danger": "Dry",
  "field.status.warning": "Low",
  "field.status.success": "Good",
  "field.overview": "Overview",
  "field.sensors": "Sensors",
  "field.history": "History",
  "field.soilMoisture": "Soil moisture",
  "field.target": "Target {low}–{high}%",
  "field.targetFrom": "Target from {low}%",
  "field.waterToday": "Water used today",
  "field.dailyLimit": "Daily limit {litres} L",
  "field.soilTemp": "Soil temperature",
  "field.tempNormal": "Normal",
  "field.tempHigh": "High",
  "field.automation": "Automation",
  "field.on": "On",
  "field.off": "Off",
  "field.adviceOnly": "Advice only",
  "field.autoAbove": "When {percent}% confident",
  "field.devices": "Devices",
  "field.addDevice": "Add device",
  "field.online": "Online",
  "field.offline": "Offline",
  "field.lastReading": "last reading {ago}",
  "field.lastSeen": "last seen {ago}",
  "field.batteryLow": "Battery low · replace soon",
  "field.battery": "Battery {percent}%",
  "field.mains": "Mains",
  "field.valveOpen": "open",
  "field.valveClosed": "closed",
  "field.recentDecisions": "Recent decisions",
  "field.allDecisions": "All decisions",
  "field.moistureChart": "Soil moisture, last 24 h",
  "field.decision.waiting": "Waiting",
  "field.decision.accepted": "Accepted",
  "field.decision.done": "Done",
  "field.decision.dismissed": "Dismissed",
  "field.confident": "{percent}% confident",
  "field.reviewed": "agronomist reviewed",
  "field.notFound": "This field isn't on your farm.",
  "field.notSeenYet": "Not seen yet · waiting for its first reading",
  "field.noDevices": "No devices yet. Add a sensor, or enter readings by hand.",
  "field.noDecisions": "No decisions for this field yet.",

  "setup.addField": "Add field",
  "setup.farm": "Farm",
  "setup.allFarms": "All farms",
  "setup.noFields": "No fields yet. Add your first field to get advice for it.",
  "setup.listFailed": "Your fields can't be loaded right now. Try again when you are online.",
  "setup.newField": "New field",
  "setup.name": "Field name",
  "setup.namePlaceholder": "e.g. North paddy",
  "setup.crop": "Crop",
  "setup.planted": "Planting date (optional)",
  "setup.plantedHint": "Year-month-day, e.g. 2026-11-20.",
  "setup.plantedInvalid": "Use year-month-day, no later than today.",
  "setup.boundary": "Field boundary",
  "setup.walkHint":
    "Walk to each corner of the field and tap “Add corner” there. Go round the field in order.",
  "setup.corners": "Corners: {count}",
  "setup.gps": "GPS within {metres} m",
  "setup.gpsRough": "GPS rough ({metres} m): wait a moment",
  "setup.addCorner": "Add corner here",
  "setup.undoCorner": "Undo last corner",
  "setup.needCorners": "Add at least 3 corners to save.",
  "setup.saveField": "Save field",
  "setup.locationDenied": "Allow location access in Settings to mark the corners.",
  "setup.locationFailed": "Your location can't be found. Step into the open and try again.",
  "setup.cornerTooClose": "You are still at the last corner. Walk to the next one.",
  "setup.defaultFarmName": "My farm",
  "setup.offline": "No connection. Try again when you are online.",
  "setup.boundaryRejected": "The boundary doesn't look right. Check the corners and try again.",
  "setup.saveFailed": "The field couldn't be saved. Try again.",

  "crop.rice": "Rice",
  "crop.chili": "Chili",
  "crop.maize": "Maize",
  "crop.cassava": "Cassava",
  "crop.vegetables": "Vegetables",

  "device.soil": "Soil sensor",
  "device.valve": "Valve",
  "device.weather": "Weather station",

  "pair.title": "Add device",
  "pair.intro": "Point the camera at the QR code on the sensor or valve.",
  "pair.cameraAsk": "The app needs the camera to read the device's QR code.",
  "pair.cameraDenied": "Allow camera access in Settings, or type the device id below.",
  "pair.allowCamera": "Allow camera",
  "pair.typeId": "Or type the device id",
  "pair.continue": "Continue",
  "pair.notADevice": "That code isn't a device. Scan the QR code on the device's label.",
  "pair.device": "Device",
  "pair.whatKind": "What is it?",
  "pair.pair": "Pair with this field",
  "pair.scanAnother": "Scan another code",
  "pair.taken": "This device is already paired with another farm's field.",
  "pair.failed": "The device couldn't be paired. Try again.",
  "pair.done": "{kind} paired",
  "pair.keyIntro": "Enter this key in the device during installation:",
  "pair.keyOnce": "Note it now: it is shown only once. Pairing the device again gives a new key.",
  "pair.topic": "Readings topic: {topic}",
  "pair.finish": "Done",

  "reading.title": "Enter a reading",
  "reading.hint": "No sensor? Measure soil moisture with a meter and enter it here.",
  "reading.save": "Save",
  "reading.saved": "Reading saved",
  "reading.failed": "The reading couldn't be saved. Try again.",

  "scan.title": "Leaf scan",
  "scan.intro": "Take a clear photo of one affected leaf, in daylight.",
  "scan.whichField": "Which field is it from?",
  "scan.takePhoto": "Take a photo",
  "scan.choosePhoto": "Choose from gallery",
  "scan.tipFill": "Fill the frame with the leaf.",
  "scan.tipShade": "Avoid strong shadows and blur.",
  "scan.cameraDenied": "Allow camera access in Settings to take a photo.",
  "scan.cameraUnavailable": "The camera isn't available. Choose a photo instead.",
  "scan.photo": "Your leaf photo",
  "scan.analysing": "Checking your photo…",
  "scan.mostLikely": "Most likely",
  "scan.outbreakLead": "{count} farms near you",
  "scan.outbreakRest": " reported {pest} this week. Check your other {crop} fields too.",
  "scan.whatToDo": "What to do now",
  "scan.again": "Scan again",
  "scan.send": "Send to agronomist",
  "scan.sampleNote": "Sample result: leaf scans are not connected to the server yet.",

  "alerts.title": "Alerts",
  "alerts.filter.all": "All",
  "alerts.filter.weather": "Weather",
  "alerts.filter.fields": "Fields",
  "alerts.filter.devices": "Devices",
  "alerts.severe": "Severe weather",
  "alerts.sentAt": "Sent {time}",
  "alerts.alsoSms": "also by SMS",
  "alerts.affectsAll": "Affects all {count} of your fields",
  "alerts.affectsSome": "Affects {count} of your fields",
  "alerts.newAdvice": "New advice: {title}",
  "alerts.waiting": "Waiting to sync: “{action}” on {field}",
  "alerts.savedOnPhone": "Saved on this phone · {time}",
  "alerts.empty": "Nothing here right now.",

  "ask.title": "Farm assistant",
  "ask.subtitle": "Answers use your own field data",
  "ask.placeholder": "Ask about your farm…",
  "ask.send": "Send",
  "ask.voice": "Speak your question",
  "ask.voiceHint": "Tap the microphone on your keyboard to speak your question.",
  "ask.thinking": "Thinking…",
  "ask.failed": "The assistant can't be reached right now. Try again when you are online.",
  "ask.forecast": "Forecast · {time}",
  "ask.advice": "Advice {time}",
  "ask.sensor": "{name} · {time}",
  "ask.adviceOnly": "Advice only. The assistant cannot open your valves.",
  "ask.intro": "Ask anything about your fields, crops or the weather.",
  "ask.demoOnly": "Demo mode: the assistant only answers the suggested questions.",
  "ask.suggest.water": "Why do I need to water {field} today?",
  "ask.suggest.wait": "Can it wait until tomorrow?",
  "ask.suggest.harvest": "When should I harvest?",
  "ask.suggest.chili": "Is my chili healthy?",

  "time.today": "Today {time}",
  "time.yesterday": "Yesterday {time}",
  "time.yesterdayMid": "yesterday {time}",
} as const;

export type MessageKey = keyof typeof en;
type Messages = Record<MessageKey, string>;

const km: Messages = {
  "lang.label": "ភាសា",

  "signIn.tagline": "ដំបូន្មានទាន់ពេលសម្រាប់គ្រប់ស្រែចម្ការ ពីទិន្នន័យកសិដ្ឋានរបស់អ្នកផ្ទាល់។",
  "signIn.expired": "អ្នកត្រូវបានចាកចេញ ដោយសារមិនបានប្រើយូរ។ សូមចូលម្តងទៀត។",
  "signIn.phone": "លេខទូរស័ព្ទ",
  "signIn.phonePlaceholder": "លេខទូរស័ព្ទ",
  "signIn.phoneInvalid": "សូមបញ្ចូលលេខទូរស័ព្ទរបស់អ្នក ដោយមិនបាច់ដាក់លេខកូដប្រទេស។",
  "signIn.code": "លេខកូដពីសារ SMS",
  "signIn.codeSentTo": "យើងបានផ្ញើលេខកូដ ៦ ខ្ទង់ទៅ {phone}។",
  "signIn.codeWrong": "លេខកូដមិនត្រឹមត្រូវទេ។ សូមពិនិត្យសារ SMS ហើយព្យាយាមម្ដងទៀត។",
  "signIn.resendIn": "ផ្ញើម្ដងទៀតក្នុងរយៈពេល {time}",
  "signIn.resend": "ផ្ញើលេខកូដថ្មី",
  "signIn.changeNumber": "ប្ដូរលេខ",
  "signIn.sendCode": "ផ្ញើលេខកូដ",
  "signIn.continue": "បន្ត",
  "signIn.privacy": "ទិន្នន័យកសិដ្ឋានជារបស់អ្នក។ អ្នកអាចនាំចេញ ឬលុបវាបានគ្រប់ពេល។",
  "signIn.smsOnly": "គ្មានស្មាតហ្វូនទេ? ដំបូន្មានក៏អាចផ្ញើតាមសារ SMS បានដែរ។",
  "signIn.demo": "របៀបសាកល្បង៖ មិនមានការផ្ញើសារ SMS ទេ។ សូមប្រើលេខកូដ {code}។",

  "error.network": "មិនអាចភ្ជាប់ទៅម៉ាស៊ីនមេបានទេ។ សូមពិនិត្យការតភ្ជាប់ ហើយព្យាយាមម្ដងទៀត។",
  "error.generic": "មានបញ្ហាកើតឡើង។ សូមព្យាយាមម្ដងទៀត។",

  "home.morning": "អរុណសួស្តី",
  "home.afternoon": "ទិវាសួស្តី",
  "home.evening": "សាយណ្ហសួស្តី",
  "home.alerts": "ការជូនដំណឹង",
  "home.account": "គណនី",
  "home.attention": "ត្រូវការការយកចិត្តទុកដាក់",
  "home.newCount": "ថ្មី {count}",
  "home.allDone": "ពេលនេះមិនមានអ្វីត្រូវធ្វើទេ។ យើងនឹងប្រាប់អ្នកនៅពេលមាន។",
  "home.confidentAgo": "ជឿជាក់ {percent}% · {ago}",
  "home.aboutMinutes": "ប្រហែល {minutes} នាទី",
  "home.startWatering": "ចាប់ផ្ដើមស្រោចទឹក",
  "home.later": "ពេលក្រោយ",
  "home.details": "មើលមូលហេតុ",
  "home.yourFields": "ស្រែចម្ការរបស់អ្នក",
  "home.seeAll": "មើលទាំងអស់",
  "home.moisture": "សំណើមដី {percent}%",
  "home.noReading": "មិនទាន់មានការវាស់",
  "home.offlineTitle": "អ្នកមិនមានអ៊ីនធឺណិតទេ។",
  "home.offlineBody": "កំពុងបង្ហាញទិន្នន័យគំរូ រហូតដល់អាចភ្ជាប់ម៉ាស៊ីនមេបាន។",
  "home.sampleTitle": "ដំបូន្មានគំរូ",
  "home.sampleBody": "សូមភ្ជាប់ម៉ាស៊ីនមេ ដើម្បីអនុវត្តតាមដំបូន្មានពិត។",
  "home.startedTitle": "បានចាប់ផ្ដើមស្រោចទឹក",
  "home.snoozedTitle": "យើងនឹងរំលឹកអ្នកពេលក្រោយ",
  "home.sendFailed": "ផ្ញើមិនបានទេ។ សូមព្យាយាមម្ដងទៀត។",
  "home.signOutTitle": "ចាកចេញពីទូរស័ព្ទនេះ?",
  "home.signOut": "ចាកចេញ",
  "home.cancel": "បោះបង់",

  "advice.irrigation": "ការស្រោចស្រព",
  "advice.pest": "សត្វល្អិត",
  "advice.fertilizer": "ជី",

  "weather.clear": "មានពន្លឺថ្ងៃ",
  "weather.partly_cloudy": "មានពពកខ្លះ",
  "weather.cloudy": "មានពពក",
  "weather.rain": "ភ្លៀង",
  "weather.storm": "ព្យុះ",
  "weather.noRainDays": "មិនមានភ្លៀងរយៈពេល {days} ថ្ងៃខាងមុខ",
  "weather.noRainDay": "មិនមានភ្លៀងរយៈពេល 1 ថ្ងៃខាងមុខ",
  "weather.noRain": "មិនមានភ្លៀងទេ",
  "weather.rainNow": "កំពុងភ្លៀង",
  "weather.rainIn": "អាចមានភ្លៀងក្នុងរយៈពេល {hours} ម៉ោង",
  "weather.humidity": "សំណើម {percent}%",
  "weather.wind": "ខ្យល់ {speed} គ.ម/ម៉ោង",

  "time.justNow": "អម្បាញ់មិញ",
  "time.minutesAgo": "{n} នាទីមុន",
  "time.hoursAgo": "{n} ម៉ោងមុន",
  "time.daysAgo": "{n} ថ្ងៃមុន",

  "tabs.home": "ទំព័រដើម",
  "tabs.fields": "ស្រែចម្ការ",
  "tabs.scan": "ស្កេន",
  "tabs.alerts": "ការជូនដំណឹង",
  "tabs.ask": "សួរ",
  "common.back": "ត្រឡប់ក្រោយ",
  "common.cancel": "បោះបង់",

  "home.offlineSaved":
    "កំពុងបង្ហាញទិន្នន័យដែលបានរក្សាទុកពីម៉ោង {time}។ សកម្មភាពរបស់អ្នកនឹងធ្វើសមកាលកម្ម នៅពេលភ្ជាប់ឡើងវិញ។",
  "home.queuedTitle": "បានរក្សាទុកនៅលើទូរស័ព្ទនេះ",
  "home.queuedBody": "វានឹងត្រូវផ្ញើ នៅពេលអ្នកមានអ៊ីនធឺណិតវិញ។",

  "advice.title.irrigation": "ដំបូន្មានស្រោចស្រព",
  "advice.title.weather": "អាកាសធាតុធ្ងន់ធ្ងរ",
  "advice.title.outbreak": "ការព្រមានអំពីសត្វល្អិត",
  "advice.title.pest": "ដំបូន្មានអំពីសត្វល្អិត",
  "advice.title.fertilizer": "ដំបូន្មានអំពីជី",
  "advice.waterNow": "ស្រោចទឹកឥឡូវ៖ {litres} លីត្រ",
  "advice.minutes": "ស្រោចទឹកប្រហែល {minutes} នាទី។",
  "advice.confidence": "កម្រិតជឿជាក់",
  "advice.level.high": "ខ្ពស់",
  "advice.level.medium": "មធ្យម",
  "advice.level.low": "ទាប",
  "advice.confidenceValue": "{percent}% · {level}",
  "advice.why": "ហេតុអ្វីយើងណែនាំបែបនេះ",
  "advice.chartStart": "២៤ ម៉ោងមុន",
  "advice.chartNow": "ឥឡូវ {percent}%",
  "advice.chartTarget": "គោលដៅ {percent}%",
  "advice.chartLabel": "សំណើមដីក្នុងរយៈពេល ២៤ ម៉ោងចុងក្រោយ៖ ពី {from}% ដល់ {to}%។ គោលដៅ {target}%។",
  "advice.checksPassed": "បានឆ្លងកាត់ការត្រួតពិនិត្យសុវត្ថិភាព",
  "advice.action.irrigate": "ស្រោចទឹកឥឡូវ",
  "advice.action.auto": "កំពុងស្រោចទឹកដោយស្វ័យប្រវត្តិ",
  "advice.action.wait": "មិនចាំបាច់ស្រោចទឹក",
  "advice.action.agronomist": "ពីអ្នកជំនាញកសិកម្មរបស់អ្នក",
  "advice.action.weather": "អាកាសធាតុធ្ងន់ធ្ងរ",
  "advice.action.outbreak": "សត្វល្អិតនៅក្បែរ",
  "advice.autoWatering": "កំពុងស្រោចទឹកដោយស្វ័យប្រវត្តិ៖ {litres} លីត្រ",
  "advice.noWater": "មិនចាំបាច់ស្រោចទឹក",
  "advice.reason.moisture": "សំណើមដីគឺ {percent}%។",
  "advice.reason.target": "គោលដៅគឺ {low}–{high}%។",
  "advice.reason.rain": "រំពឹងថាមានភ្លៀង {mm} មម ក្នុង ១២ ម៉ោងខាងមុខ។",
  "advice.reason.noRain": "មិនរំពឹងថាមានភ្លៀងក្នុង ១២ ម៉ោងខាងមុខទេ។",
  "advice.reason.watered": "បានស្រោចទឹក {litres} លីត្រ រួចហើយថ្ងៃនេះ។",
  "advice.check.daily_water_cap": "ក្រោមកម្រិតទឹកប្រចាំថ្ងៃ",
  "advice.check.rain_forecast": "គ្មានភ្លៀងខ្លាំងមកដល់",
  "advice.check.stale_data": "ទិន្នន័យសេនស័រថ្មីៗ",
  "advice.check.automation_off": "ការស្រោចទឹកស្វ័យប្រវត្តិបានបើក",
  "advice.check.low_confidence": "ជឿជាក់គ្រប់គ្រាន់ដើម្បីស្រោចទឹកស្វ័យប្រវត្តិ",
  "advice.notAuto.daily_water_cap": "មិនបានស្រោចទឹកដោយស្វ័យប្រវត្តិ៖ វានឹងលើសកម្រិតទឹកប្រចាំថ្ងៃ។",
  "advice.notAuto.rain_forecast": "មិនបានស្រោចទឹកដោយស្វ័យប្រវត្តិ៖ ភ្លៀងខ្លាំងកំពុងមកដល់។",
  "advice.notAuto.stale_data": "មិនបានស្រោចទឹកដោយស្វ័យប្រវត្តិ៖ គ្មានការវាស់សេនស័រថ្មីៗ។",
  "advice.notAuto.automation_off": "មិនបានស្រោចទឹកដោយស្វ័យប្រវត្តិ៖ ការស្រោចទឹកស្វ័យប្រវត្តិត្រូវបានបិទសម្រាប់ស្រែនេះ។",
  "advice.notAuto.low_confidence": "មិនបានស្រោចទឹកដោយស្វ័យប្រវត្តិ៖ ដំបូន្មានមិនទាន់ជឿជាក់គ្រប់គ្រាន់។",
  "advice.autoTitle": "ស្រោចទឹកដោយស្វ័យប្រវត្តិលើកក្រោយ",
  "advice.autoBody": "តែនៅពេលកម្រិតជឿជាក់ពី {percent}% ឡើងទៅ",
  "advice.autoOn": "ការស្រោចទឹកស្វ័យប្រវត្តិបានបើក",
  "advice.autoOff": "ការស្រោចទឹកស្វ័យប្រវត្តិបានបិទ",
  "advice.autoFailed": "មិនអាចប្ដូរការស្រោចទឹកស្វ័យប្រវត្តិបានទេ។ សូមព្យាយាមម្ដងទៀត។",
  "advice.wrong": "ដំបូន្មាននេះហាក់ដូចជាមិនត្រឹមត្រូវ",
  "advice.wrongShort": "មិនត្រឹមត្រូវ",
  "advice.wrongTitle": "តើអ្វីដែលមិនត្រឹមត្រូវ?",
  "advice.wrongBody": "អ្នកជំនាញកសិកម្មរបស់អ្នកនឹងឃើញការនេះ ហើយដំបូន្មាននេះនឹងត្រូវបោះបង់។",
  "advice.wrongPlaceholder": "ឧទាហរណ៍៖ ស្រែនេះបានស្រោចទឹកកាលពីម្សិលមិញ",
  "advice.wrongSend": "ផ្ញើ",
  "advice.wrongSent": "សូមអរគុណ។ យើងនឹងប្រើវាដើម្បីកែលម្អដំបូន្មាន។",
  "advice.notFound": "ដំបូន្មាននេះលែងមានទៀតហើយ។",

  "field.status.danger": "ស្ងួត",
  "field.status.warning": "ទាប",
  "field.status.success": "ល្អ",
  "field.overview": "ទិដ្ឋភាពទូទៅ",
  "field.sensors": "សេនស័រ",
  "field.history": "ប្រវត្តិ",
  "field.soilMoisture": "សំណើមដី",
  "field.target": "គោលដៅ {low}–{high}%",
  "field.targetFrom": "គោលដៅចាប់ពី {low}%",
  "field.waterToday": "ទឹកដែលបានប្រើថ្ងៃនេះ",
  "field.dailyLimit": "កម្រិតប្រចាំថ្ងៃ {litres} លីត្រ",
  "field.soilTemp": "សីតុណ្ហភាពដី",
  "field.tempNormal": "ធម្មតា",
  "field.tempHigh": "ខ្ពស់",
  "field.automation": "ស្វ័យប្រវត្តិកម្ម",
  "field.on": "បើក",
  "field.off": "បិទ",
  "field.adviceOnly": "ដំបូន្មានតែប៉ុណ្ណោះ",
  "field.autoAbove": "នៅពេលជឿជាក់ {percent}%",
  "field.devices": "ឧបករណ៍",
  "field.addDevice": "បន្ថែមឧបករណ៍",
  "field.online": "កំពុងដំណើរការ",
  "field.offline": "ដាច់ការតភ្ជាប់",
  "field.lastReading": "ការអានចុងក្រោយ {ago}",
  "field.lastSeen": "ឃើញចុងក្រោយ {ago}",
  "field.batteryLow": "ថ្មខ្សោយ · សូមប្ដូរឆាប់ៗ",
  "field.battery": "ថ្ម {percent}%",
  "field.mains": "ភ្លើងផ្ទាល់",
  "field.valveOpen": "បើក",
  "field.valveClosed": "បិទ",
  "field.recentDecisions": "ការសម្រេចចិត្តថ្មីៗ",
  "field.allDecisions": "ការសម្រេចចិត្តទាំងអស់",
  "field.moistureChart": "សំណើមដី ២៤ ម៉ោងចុងក្រោយ",
  "field.decision.waiting": "កំពុងរង់ចាំ",
  "field.decision.accepted": "បានទទួលយក",
  "field.decision.done": "រួចរាល់",
  "field.decision.dismissed": "បានបោះបង់",
  "field.confident": "ជឿជាក់ {percent}%",
  "field.reviewed": "អ្នកជំនាញបានពិនិត្យ",
  "field.notFound": "ស្រែនេះមិនមែននៅក្នុងកសិដ្ឋានរបស់អ្នកទេ។",
  "field.notSeenYet": "មិនទាន់ឃើញ · កំពុងរង់ចាំការវាស់ដំបូង",
  "field.noDevices": "មិនទាន់មានឧបករណ៍។ បន្ថែមសេនស័រ ឬបញ្ចូលការវាស់ដោយដៃ។",
  "field.noDecisions": "មិនទាន់មានការសម្រេចចិត្តសម្រាប់ស្រែនេះទេ។",

  "setup.addField": "បន្ថែមស្រែ",
  "setup.farm": "កសិដ្ឋាន",
  "setup.allFarms": "កសិដ្ឋានទាំងអស់",
  "setup.noFields": "មិនទាន់មានស្រែនៅឡើយទេ។ បន្ថែមស្រែដំបូងរបស់អ្នក ដើម្បីទទួលបានដំបូន្មាន។",
  "setup.listFailed": "មិនអាចផ្ទុកស្រែរបស់អ្នកបានទេពេលនេះ។ សូមព្យាយាមម្តងទៀតនៅពេលមានអ៊ីនធឺណិត។",
  "setup.newField": "ស្រែថ្មី",
  "setup.name": "ឈ្មោះស្រែ",
  "setup.namePlaceholder": "ឧ. ស្រែខាងជើង",
  "setup.crop": "ដំណាំ",
  "setup.planted": "ថ្ងៃដាំ (មិនបង្ខំ)",
  "setup.plantedHint": "ឆ្នាំ-ខែ-ថ្ងៃ ឧ. 2026-11-20។",
  "setup.plantedInvalid": "សូមប្រើ ឆ្នាំ-ខែ-ថ្ងៃ មិនលើសពីថ្ងៃនេះ។",
  "setup.boundary": "ព្រំប្រទល់ស្រែ",
  "setup.walkHint": "ដើរទៅជ្រុងនីមួយៗនៃស្រែ ហើយចុច «បន្ថែមជ្រុង» នៅទីនោះ។ ដើរជុំវិញស្រែតាមលំដាប់។",
  "setup.corners": "ជ្រុង៖ {count}",
  "setup.gps": "GPS ត្រឹមត្រូវក្នុង {metres} ម",
  "setup.gpsRough": "GPS មិនច្បាស់ ({metres} ម)៖ សូមរង់ចាំបន្តិច",
  "setup.addCorner": "បន្ថែមជ្រុងនៅទីនេះ",
  "setup.undoCorner": "លុបជ្រុងចុងក្រោយ",
  "setup.needCorners": "បន្ថែមយ៉ាងហោចណាស់ ៣ ជ្រុង ដើម្បីរក្សាទុក។",
  "setup.saveField": "រក្សាទុកស្រែ",
  "setup.locationDenied": "សូមអនុញ្ញាតទីតាំងនៅក្នុងការកំណត់ ដើម្បីសម្គាល់ជ្រុង។",
  "setup.locationFailed": "រកមិនឃើញទីតាំងរបស់អ្នកទេ។ សូមចេញទៅកន្លែងវាល ហើយព្យាយាមម្តងទៀត។",
  "setup.cornerTooClose": "អ្នកនៅតែនៅជ្រុងចុងក្រោយ។ សូមដើរទៅជ្រុងបន្ទាប់។",
  "setup.defaultFarmName": "កសិដ្ឋានរបស់ខ្ញុំ",
  "setup.offline": "គ្មានការតភ្ជាប់។ សូមព្យាយាមម្តងទៀតនៅពេលមានអ៊ីនធឺណិត។",
  "setup.boundaryRejected": "ព្រំប្រទល់មើលទៅមិនត្រឹមត្រូវ។ សូមពិនិត្យជ្រុង ហើយព្យាយាមម្តងទៀត។",
  "setup.saveFailed": "មិនអាចរក្សាទុកស្រែបានទេ។ សូមព្យាយាមម្តងទៀត។",

  "crop.rice": "ស្រូវ",
  "crop.chili": "ម្ទេស",
  "crop.maize": "ពោត",
  "crop.cassava": "ដំឡូងមី",
  "crop.vegetables": "បន្លែ",

  "device.soil": "សេនស័រដី",
  "device.valve": "វ៉ាល់",
  "device.weather": "ស្ថានីយអាកាសធាតុ",

  "pair.title": "បន្ថែមឧបករណ៍",
  "pair.intro": "តម្រង់កាមេរ៉ាទៅកូដ QR នៅលើសេនស័រ ឬវ៉ាល់។",
  "pair.cameraAsk": "កម្មវិធីត្រូវការកាមេរ៉ា ដើម្បីអានកូដ QR របស់ឧបករណ៍។",
  "pair.cameraDenied": "សូមអនុញ្ញាតកាមេរ៉ានៅក្នុងការកំណត់ ឬវាយលេខសម្គាល់ឧបករណ៍ខាងក្រោម។",
  "pair.allowCamera": "អនុញ្ញាតកាមេរ៉ា",
  "pair.typeId": "ឬវាយលេខសម្គាល់ឧបករណ៍",
  "pair.continue": "បន្ត",
  "pair.notADevice": "កូដនោះមិនមែនជាឧបករណ៍ទេ។ សូមស្កេនកូដ QR នៅលើស្លាកឧបករណ៍។",
  "pair.device": "ឧបករណ៍",
  "pair.whatKind": "តើវាជាអ្វី?",
  "pair.pair": "ភ្ជាប់ជាមួយស្រែនេះ",
  "pair.scanAnother": "ស្កេនកូដផ្សេងទៀត",
  "pair.taken": "ឧបករណ៍នេះត្រូវបានភ្ជាប់ជាមួយស្រែរបស់កសិដ្ឋានផ្សេងរួចហើយ។",
  "pair.failed": "មិនអាចភ្ជាប់ឧបករណ៍បានទេ។ សូមព្យាយាមម្តងទៀត។",
  "pair.done": "បានភ្ជាប់{kind}",
  "pair.keyIntro": "បញ្ចូលកូនសោនេះទៅក្នុងឧបករណ៍ពេលដំឡើង៖",
  "pair.keyOnce": "សូមកត់ទុកឥឡូវនេះ៖ វាបង្ហាញតែម្តងប៉ុណ្ណោះ។ ការភ្ជាប់ឧបករណ៍ម្តងទៀតនឹងផ្តល់កូនសោថ្មី។",
  "pair.topic": "ប្រធានបទទិន្នន័យ៖ {topic}",
  "pair.finish": "រួចរាល់",

  "reading.title": "បញ្ចូលការវាស់",
  "reading.hint": "គ្មានសេនស័រ? វាស់សំណើមដីដោយឧបករណ៍វាស់ ហើយបញ្ចូលវានៅទីនេះ។",
  "reading.save": "រក្សាទុក",
  "reading.saved": "បានរក្សាទុកការវាស់",
  "reading.failed": "មិនអាចរក្សាទុកការវាស់បានទេ។ សូមព្យាយាមម្តងទៀត។",

  "scan.title": "ស្កេនស្លឹក",
  "scan.intro": "ថតរូបស្លឹកដែលមានបញ្ហាមួយសន្លឹកឱ្យច្បាស់ នៅពេលថ្ងៃ។",
  "scan.whichField": "តើវាមកពីស្រែណា?",
  "scan.takePhoto": "ថតរូប",
  "scan.choosePhoto": "ជ្រើសរើសពីវិចិត្រសាល",
  "scan.tipFill": "ឱ្យស្លឹកពេញរូបភាព។",
  "scan.tipShade": "ជៀសវាងស្រមោលខ្លាំង និងរូបព្រិល។",
  "scan.cameraDenied": "សូមអនុញ្ញាតកាមេរ៉ានៅក្នុងការកំណត់ ដើម្បីថតរូប។",
  "scan.cameraUnavailable": "មិនអាចប្រើកាមេរ៉ាបានទេ។ សូមជ្រើសរើសរូបភាពជំនួសវិញ។",
  "scan.photo": "រូបស្លឹករបស់អ្នក",
  "scan.analysing": "កំពុងពិនិត្យរូបភាពរបស់អ្នក…",
  "scan.mostLikely": "ទំនងបំផុត",
  "scan.outbreakLead": "កសិដ្ឋាន {count} នៅជិតអ្នក",
  "scan.outbreakRest": " បានរាយការណ៍ពី {pest} សប្ដាហ៍នេះ។ សូមពិនិត្យស្រែ{crop}ផ្សេងទៀតរបស់អ្នកផងដែរ។",
  "scan.whatToDo": "អ្វីដែលត្រូវធ្វើឥឡូវនេះ",
  "scan.again": "ស្កេនម្ដងទៀត",
  "scan.send": "ផ្ញើទៅអ្នកជំនាញ",
  "scan.sampleNote": "លទ្ធផលគំរូ៖ ការស្កេនស្លឹកមិនទាន់ភ្ជាប់ទៅម៉ាស៊ីនមេនៅឡើយទេ។",

  "alerts.title": "ការជូនដំណឹង",
  "alerts.filter.all": "ទាំងអស់",
  "alerts.filter.weather": "អាកាសធាតុ",
  "alerts.filter.fields": "ស្រែចម្ការ",
  "alerts.filter.devices": "ឧបករណ៍",
  "alerts.severe": "អាកាសធាតុធ្ងន់ធ្ងរ",
  "alerts.sentAt": "បានផ្ញើម៉ោង {time}",
  "alerts.alsoSms": "ក៏ផ្ញើតាម SMS ដែរ",
  "alerts.affectsAll": "ប៉ះពាល់ដល់ស្រែទាំង {count} របស់អ្នក",
  "alerts.affectsSome": "ប៉ះពាល់ដល់ស្រែ {count} របស់អ្នក",
  "alerts.newAdvice": "ដំបូន្មានថ្មី៖ {title}",
  "alerts.waiting": "កំពុងរង់ចាំធ្វើសមកាលកម្ម៖ “{action}” លើ {field}",
  "alerts.savedOnPhone": "បានរក្សាទុកនៅលើទូរស័ព្ទនេះ · {time}",
  "alerts.empty": "ពេលនេះមិនមានអ្វីទេ។",

  "ask.title": "ជំនួយការកសិដ្ឋាន",
  "ask.subtitle": "ចម្លើយប្រើទិន្នន័យស្រែរបស់អ្នកផ្ទាល់",
  "ask.placeholder": "សួរអំពីកសិដ្ឋានរបស់អ្នក…",
  "ask.send": "ផ្ញើ",
  "ask.voice": "និយាយសំណួររបស់អ្នក",
  "ask.voiceHint": "ចុចមីក្រូហ្វូននៅលើក្ដារចុចរបស់អ្នក ដើម្បីនិយាយសំណួរ។",
  "ask.thinking": "កំពុងគិត…",
  "ask.failed": "ពេលនេះមិនអាចភ្ជាប់ទៅជំនួយការបានទេ។ សូមព្យាយាមម្ដងទៀត នៅពេលអ្នកមានអ៊ីនធឺណិត។",
  "ask.forecast": "ការព្យាករណ៍ · {time}",
  "ask.advice": "ដំបូន្មាន {time}",
  "ask.sensor": "{name} · {time}",
  "ask.adviceOnly": "ដំបូន្មានតែប៉ុណ្ណោះ។ ជំនួយការមិនអាចបើកវ៉ាល់ទឹករបស់អ្នកបានទេ។",
  "ask.intro": "សួរអ្វីក៏បានអំពីស្រែ ដំណាំ ឬអាកាសធាតុរបស់អ្នក។",
  "ask.demoOnly": "របៀបសាកល្បង៖ ជំនួយការឆ្លើយតែសំណួរដែលបានណែនាំប៉ុណ្ណោះ។",
  "ask.suggest.water": "ហេតុអ្វីខ្ញុំត្រូវស្រោចទឹក {field} ថ្ងៃនេះ?",
  "ask.suggest.wait": "តើអាចរង់ចាំដល់ថ្ងៃស្អែកបានទេ?",
  "ask.suggest.harvest": "តើពេលណាខ្ញុំគួរប្រមូលផល?",
  "ask.suggest.chili": "តើម្ទេសរបស់ខ្ញុំមានសុខភាពល្អទេ?",

  "time.today": "ថ្ងៃនេះ {time}",
  "time.yesterday": "ម្សិលមិញ {time}",
  "time.yesterdayMid": "ម្សិលមិញ {time}",
};

export const LANGUAGES = [
  { code: "en", name: "English", locale: "en-GB", messages: en as Messages },
  { code: "km", name: "ខ្មែរ", locale: "km-KH", messages: km },
] as const;

export type LanguageCode = (typeof LANGUAGES)[number]["code"];
export type Vars = Record<string, string | number>;

const STORAGE_KEY = "app.language";

function languageFor(code: string | null | undefined) {
  return LANGUAGES.find((l) => l.code === code) ?? LANGUAGES[0];
}

type I18n = {
  language: LanguageCode;
  /** BCP 47 tag for dates and numbers, e.g. `en-GB`. */
  locale: string;
  setLanguage: (code: LanguageCode) => void;
  t: (key: MessageKey, vars?: Vars) => string;
};

const I18nContext = createContext<I18n | null>(null);

export function I18nProvider({ children }: { children: ReactNode }): JSX.Element {
  const [language, setLanguageState] = useState<LanguageCode>("en");

  useEffect(() => {
    storage.get(STORAGE_KEY).then((saved) => setLanguageState(languageFor(saved).code));
  }, []);

  const value = useMemo<I18n>(() => {
    const lang = languageFor(language);
    return {
      language: lang.code,
      locale: lang.locale,
      setLanguage: (code) => {
        setLanguageState(code);
        void storage.set(STORAGE_KEY, code);
      },
      t: (key, vars) => format(lang.messages[key] ?? en[key], vars),
    };
  }, [language]);

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18n {
  const ctx = useContext(I18nContext);
  if (!ctx) throw new Error("useI18n must be used inside <I18nProvider>");
  return ctx;
}

function format(template: string, vars?: Vars): string {
  if (!vars) return template;
  return template.replace(/\{(\w+)\}/g, (match, name: string) =>
    name in vars ? String(vars[name]) : match
  );
}

/** "2 min ago" style label for an ISO timestamp. */
export function timeAgo(iso: string, t: I18n["t"], now = Date.now()): string {
  const minutes = Math.floor((now - Date.parse(iso)) / 60_000);
  if (!Number.isFinite(minutes) || minutes < 1) return t("time.justNow");
  if (minutes < 60) return t("time.minutesAgo", { n: minutes });
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return t("time.hoursAgo", { n: hours });
  return t("time.daysAgo", { n: Math.floor(hours / 24) });
}

/** 24-hour clock time, e.g. `06:12`. */
export function clockTime(iso: string, locale: string): string {
  return new Intl.DateTimeFormat(locale, {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  }).format(new Date(iso));
}

/**
 * Day and time for lists: `06:12` (or `Today 06:12`), `yesterday 18:30`, `Mon 07:40`, `28 Nov 06:05`.
 * `midSentence` is for text after a separator, where "yesterday" is not capitalised.
 */
export function dayTime(
  iso: string,
  { t, locale }: Pick<I18n, "t" | "locale">,
  { showToday = false, midSentence = false } = {},
  now = new Date()
): string {
  const date = new Date(iso);
  const time = clockTime(iso, locale);
  const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((startOfDay(now) - startOfDay(date)) / 86_400_000);
  if (days <= 0) return showToday ? t("time.today", { time }) : time;
  if (days === 1) return t(midSentence ? "time.yesterdayMid" : "time.yesterday", { time });
  if (days < 7) {
    return `${new Intl.DateTimeFormat(locale, { weekday: "short" }).format(date)} ${time}`;
  }
  return `${new Intl.DateTimeFormat(locale, { day: "numeric", month: "short" }).format(date)} ${time}`;
}
