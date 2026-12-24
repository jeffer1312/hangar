import * as React from 'react';

// O pacote carrega o react-native de verdade; aqui todas as linhas saem, sem a parte virtual.
export const LegendList = ({ data = [], renderItem, keyExtractor }: any) => React.createElement('div', null,
  data.map((item: any, index: number) => React.createElement(React.Fragment, { key: keyExtractor?.(item, index) ?? index }, renderItem({ item, index }))));
