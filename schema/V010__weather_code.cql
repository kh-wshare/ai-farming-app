-- V010: the forecast's weather type per hour, for the app's weather card (FR-05, NFR-14).

-- WMO weather code as Open-Meteo gives it (0 clear … 3 overcast, 51–67 and 80–82 rain,
-- 95–99 thunderstorm). Empty on forecasts pulled before V010: the API then infers the
-- condition from rain alone. Forecasts expire after 7 days, so these go away on their own.
ALTER TABLE weather_by_cell ADD weather_code smallint;
